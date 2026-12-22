// One memory: where it came from, what it replaced, how it has done, and what can be done to it.
import { type ReactNode, useEffect, useRef, useState } from 'react';
import { api, type Episode, type Memory, type Session, type Trace as Data, type Verdict } from './api';
import { date, plural, words } from './format';
import type { Route } from './route';
import { Button, Diff, Mark, Problem, ThreadName, Time, cx, fill, rivals, standing, useLoad } from './ui';

interface Props {
  agent: string;
  memory: string;
  route: Route;
  session: Session;
  changed: () => void;
}

export function Trace({ agent, memory, route, session, changed }: Props) {
  const { data, error, reload } = useLoad(`${agent} ${memory}`, (s) => api.trace(agent, memory, s));
  const panel = useRef<HTMLElement>(null);
  const close = () => route.set({ m: null });
  useEffect(() => panel.current?.focus(), []);
  return (
    <aside
      ref={panel}
      tabIndex={-1}
      role="dialog"
      aria-label="Memory"
      className="drawer absolute inset-y-0 right-0 z-30 flex w-full max-w-xl flex-col border-l border-line-strong bg-panel shadow-[-16px_0_40px_rgb(var(--shade)/0.12)] outline-none"
    >
      <header className="flex h-12 shrink-0 items-center justify-between border-b border-line pr-3 pl-6">
        <span className="num text-sm text-ink-3">{memory}</span>
        <Button look="quiet" onClick={close} aria-label="Close">
          Close
        </Button>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto px-6 pt-5 pb-8">
        {error ? <Problem error={error} retry={reload} /> : null}
        {data && <Body data={data} open={(ref) => route.set({ m: ref })} about={(e) => route.open('graph', { n: e })} />}
      </div>
      {data && (
        <Actions
          {...{ agent, session }}
          memory={data.memory}
          done={(forgotten) => {
            changed();
            if (forgotten) close();
            else reload();
          }}
        />
      )}
    </aside>
  );
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-8">
      <h3 className="mb-2.5 font-semibold">{title}</h3>
      {children}
    </section>
  );
}

function Body({ data, open, about }: { data: Data; open: (ref: string) => void; about: (entity: string) => void }) {
  const { memory: m, episodes, sessions, chain } = data;
  const conflicts = rivals(data.conflicts).filter((c) => !chain.some((v) => v.id === c.id));
  const s = standing(m);
  const threads = sessions?.length ? sessions : m.session ? [m.session] : [];
  return (
    <>
      <p className="belief text-xl leading-snug">{m.text}</p>
      {m.detail && <p className="belief mt-3 whitespace-pre-wrap text-ink-2">{m.detail}</p>}
      <dl className="mt-5 grid grid-cols-[8rem_1fr] gap-y-1.5 [&>dt]:text-ink-3">
        <dt>Standing</dt>
        <dd>
          <Mark tone={s.tone}>{s.word}</Mark>
        </dd>
        <dt>Kind</dt>
        <dd>
          {m.kind}
          {m.pinned && ', pinned'}
        </dd>
        <dt>True</dt>
        <dd>
          from <Time at={m.valid_from} />
          {m.valid_to ? (
            <>
              {' '}
              until <Time at={m.valid_to} />
            </>
          ) : (
            ' until now'
          )}
        </dd>
        <dt>Learned</dt>
        <dd>
          <Time at={m.recorded_at} />
        </dd>
        <dt>Vouched for by</dt>
        <dd>
          {m.trust}, <span className="num">{Math.round(m.confidence * 100)}%</span> sure
        </dd>
        {m.entities.length > 0 && (
          <>
            <dt>About</dt>
            <dd className="flex flex-wrap gap-x-3">
              {m.entities.map((e) => (
                <button key={e.ref} type="button" onClick={() => about(e.ref)} className="underline decoration-line-strong underline-offset-2 hover:decoration-ink">
                  {e.name}
                </button>
              ))}
            </dd>
          </>
        )}
      </dl>

      {conflicts.length > 0 && (
        <Part title="Contradicted by">
          {conflicts.map((c) => (
            <button key={c.id} type="button" onClick={() => open(c.ref)} className="mb-2 block w-full border-l-2 border-warn py-1 pl-3 text-left hover:bg-line/40">
              <span className="belief block">{c.text}</span>
              <span className="text-sm text-ink-3">since {date(c.valid_from)}</span>
            </button>
          ))}
        </Part>
      )}

      <Part title="Where it came from">
        {episodes?.length ? (
          episodes.map((e) => <Turns key={e.ref} episode={e} memory={m} thread={threads.find((t) => t.id === e.session) ?? threads[0]} />)
        ) : (
          <p className="text-ink-2">
            Written directly{m.created_by ? ` by ${m.created_by.split(':')[0].startsWith('adm') ? 'an admin' : words(m.created_by)}` : ''}
            {threads[0] ? (
              <>
                , <ThreadName of={threads[0]} />
              </>
            ) : null}
            . No conversation is kept behind it.
          </p>
        )}
      </Part>

      {chain.length > 1 && (
        <Part title="How this belief changed">
          <Lineage chain={chain} current={m.id} open={open} />
        </Part>
      )}

      <Part title="How it has done">
        <Record of={m} />
      </Part>
    </>
  );
}

function Turns({ episode: e, memory: m, thread }: { episode: Episode; memory: Memory; thread?: { id: string } }) {
  const cited = new Set((m.evidence ?? []).filter((x) => x.episode === e.ref || x.episode === e.id).map((x) => x.seq));
  const shown = e.messages ?? [];
  const more = (e.total_messages ?? shown.length) - shown.length;
  return (
    <article className="mb-4">
      <p className="mb-2 text-sm text-ink-3">
        <Time at={e.occurred_at} />
        {thread && (
          <>
            , <ThreadName of={thread} />
          </>
        )}
      </p>
      {e.purged && <p className="text-ink-2">This conversation was purged.</p>}
      <ol>
        {shown.map((t) => (
          <li key={t.seq} className={cx('grid grid-cols-[5.5rem_1fr] border-l-2 py-1.5 pl-3', cited.has(t.seq) ? 'border-ok' : 'border-line')}>
            <span className="text-sm leading-6 text-ink-3">{t.name || t.role}</span>
            <span className={cx('whitespace-pre-wrap', !cited.has(t.seq) && 'text-ink-2')}>{t.text}</span>
          </li>
        ))}
      </ol>
      {more > 0 && <p className="mt-1.5 pl-3 text-sm text-ink-3">{plural(more, 'more message')} in this conversation</p>}
    </article>
  );
}

function Lineage({ chain, current, open }: { chain: Memory[]; current: string; open: (ref: string) => void }) {
  return (
    <ol>
      {chain.map((v, i) => {
        const s = standing(v);
        return (
          <li key={v.id} className="relative pb-4 pl-5 last:pb-0">
            {i < chain.length - 1 && <span aria-hidden className="absolute top-2 -bottom-2 left-[3px] w-px bg-line-strong" />}
            <span aria-hidden className={cx('absolute top-2 left-0 size-[7px] rounded-full', fill(s.tone))} />
            <button type="button" disabled={v.id === current} onClick={() => open(v.ref)} className="block w-full text-left enabled:hover:underline">
              <span className={cx('belief block', v.id !== current && 'text-ink-2')}>
                {i ? <Diff before={chain[i - 1].text} after={v.text} /> : v.text}
              </span>
            </button>
            <span className="text-sm text-ink-3">
              {date(v.valid_from)} to {v.valid_to ? date(v.valid_to) : 'now'}
              {v.id === current && ', this one'}
            </span>
          </li>
        );
      })}
    </ol>
  );
}

const SAID: Record<string, string> = { misled: 'Marked misleading', irrelevant: 'Marked irrelevant', helped: 'Marked helpful' };

function Record({ of: m }: { of: Memory }) {
  const u = m.utility;
  if (!u?.ratings && !m.feedback.length) return <p className="text-ink-2">No agent has said yet whether it helped.</p>;
  return (
    <ul className="space-y-1">
      {u && u.ratings > 0 && (
        <li>
          Helps <span className="num">{Math.round(u.helps * 100)}%</span> of the time, from {plural(Math.round(u.ratings), 'rating')}
        </li>
      )}
      {m.feedback.map((f) => (
        <li key={f.at + f.verdict}>
          {SAID[f.verdict] ?? words(f.verdict)} <Time at={f.at} />
          {f.any_question ? '' : ', for one question'}
        </li>
      ))}
    </ul>
  );
}

function Actions({ agent, session, memory: m, done }: { agent: string; session: Session; memory: Memory; done: (forgotten: boolean) => void }) {
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState('');
  const [error, setError] = useState<unknown>();
  const dialog = useRef<HTMLDialogElement>(null);
  const run = async (said: string, input: Parameters<typeof api.act>[1]) => {
    setBusy(true);
    setError(undefined);
    try {
      await api.act(agent, input);
      setNote(said);
      done(input.action === 'forget');
    } catch (e) {
      setNote('');
      setError(e);
    } finally {
      setBusy(false);
      dialog.current?.close();
    }
  };
  const rate = (verdict: Verdict, said: string) => run(said, { action: 'reflect', ref: m.ref, verdict });
  const off = busy || !session.writes || m.status !== 'active';
  return (
    <footer className="shrink-0 border-t border-line px-6 py-3">
      {error ? (
        <div className="mb-2">
          <Problem error={error} />
        </div>
      ) : null}
      {!session.writes && <p className="mb-2 text-ink-2">Admin changes need a login from the last 5 minutes. Run agent-memoryd ui login again.</p>}
      <div className="flex items-center gap-2">
        <Button disabled={off} onClick={() => run(m.pinned ? 'Unpinned' : 'Pinned', { action: m.pinned ? 'unpin' : 'pin', ref: m.ref })}>
          {m.pinned ? 'Unpin' : 'Pin'}
        </Button>
        <Button disabled={off} onClick={() => rate('helped', 'Marked helpful')}>
          Helpful
        </Button>
        <Button disabled={off} onClick={() => rate('irrelevant', 'Marked irrelevant')}>
          Irrelevant
        </Button>
        <span role="status" className="text-sm text-ink-2">
          {note}
        </span>
        <Button look="quiet" className="ml-auto text-bad" disabled={off} onClick={() => dialog.current?.showModal()}>
          Forget…
        </Button>
      </div>
      <dialog ref={dialog} className="m-auto w-full max-w-md rounded-lg border border-line-strong bg-panel p-6 text-ink">
        <h2 className="text-lg font-semibold">Forget this memory?</h2>
        <p className="belief mt-3 border-l-2 border-bad pl-3">{m.text}</p>
        <p className="mt-3 text-ink-2">The agent stops recalling it at once. This cannot be undone from here.</p>
        <div className="mt-5 flex justify-end gap-2">
          <Button autoFocus onClick={() => dialog.current?.close()}>
            Keep it
          </Button>
          <Button look="danger" disabled={busy} onClick={() => run('Forgotten', { action: 'forget', ref: m.ref, confirm: m.ref })}>
            Forget
          </Button>
        </div>
      </dialog>
    </footer>
  );
}
