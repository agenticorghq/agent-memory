// What the agent would be told: the same Recall, run without leaving a trace.
import { type FormEvent, type KeyboardEvent, type ReactNode, useCallback, useEffect, useRef, useState } from 'react';
import type { ViewProps } from '../App';
import { api, type Recall } from '../api';
import { date, millis, plural, words } from '../format';
import { Button, Key, Mark, Problem, type Tone, cx } from '../ui';

/** The verdict in plain words. */
const VERDICT: Record<string, [Tone, string, string]> = {
  answerable: ['ok', 'Answerable', 'The memories below support an answer.'],
  conflict: ['warn', 'Conflicting', 'The memories disagree. The agent is told both sides.'],
  ambiguous: ['warn', 'Ambiguous', 'The question fits more than one thing the agent remembers.'],
  abstain: ['past', 'No grounded answer', 'Nothing here supports an answer, so the agent is told to say so.'],
  insufficient: ['past', 'No grounded answer', 'Nothing here supports an answer, so the agent is told to say so.'],
};

interface Run {
  query: string;
  as_of: string;
  answer?: Recall;
  error?: unknown;
}

export function RecallLab({ route, agent }: ViewProps) {
  const [query, setQuery] = useState(route.get('q'));
  const [when, setWhen] = useState(route.get('as_of').slice(0, 10));
  const [k, setK] = useState(8);
  const [busy, setBusy] = useState(false);
  const [runs, setRuns] = useState<Run[]>([]);
  const field = useRef<HTMLTextAreaElement>(null);

  const ask = useCallback(
    async (q: string, day: string) => {
      if (!q.trim()) return;
      const as_of = day ? new Date(`${day}T12:00`).toISOString() : '';
      setBusy(true);
      const run: Run = { query: q.trim(), as_of };
      try {
        run.answer = await api.recall(agent, { query: run.query, k, ...(as_of && { as_of }) });
      } catch (error) {
        run.error = error;
      }
      setRuns((r) => [run, ...r].slice(0, 8));
      setBusy(false);
    },
    [agent, k],
  );

  // A question from ⌘K runs as it arrives.
  const asked = route.get('run') ? route.get('q') : '';
  const latest = useRef(ask);
  latest.current = ask;
  useEffect(() => {
    if (!asked) return field.current?.focus();
    setQuery(asked);
    route.set({ run: null }, true);
    void latest.current(asked, '');
  }, [asked]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    route.set({ q: query.trim(), as_of: when }, true);
    void ask(query, when);
  };
  const keys = (e: KeyboardEvent<HTMLFormElement>) => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) submit(e);
  };
  const [last, ...earlier] = runs;
  return (
    <div className="grid h-full grid-cols-[22rem_minmax(0,1fr)] max-lg:grid-cols-1 max-lg:overflow-y-auto">
      <div className="flex flex-col border-line px-7 pt-6 pb-8 lg:overflow-y-auto lg:border-r">
        <h1 className="text-xl font-semibold">Recall lab</h1>
        <p className="mt-1 text-ink-2">Ask as the agent would. Trying things here changes nothing it remembers.</p>
        <form onSubmit={submit} onKeyDown={keys} className="mt-5 flex flex-col gap-4">
          <label>
            <span className="mb-1 block text-ink-2">Question, in any language</span>
            <textarea
              ref={field}
              rows={4}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              className="belief block w-full resize-y rounded-md border border-line-strong bg-raised px-3 py-2"
            />
          </label>
          <div className="flex gap-3">
            <label className="flex-1">
              <span className="mb-1 block text-ink-2">As of</span>
              <input type="date" value={when} max={new Date().toISOString().slice(0, 10)} onChange={(e) => setWhen(e.target.value)} className="field num w-full" />
            </label>
            <label className="w-24">
              <span className="mb-1 block text-ink-2">At most</span>
              <input type="number" min={1} max={50} value={k} onChange={(e) => setK(Number(e.target.value) || 8)} className="field num w-full" />
            </label>
          </div>
          <div className="flex items-center gap-3">
            <Button type="submit" look="primary" disabled={busy || !query.trim()}>
              {busy ? 'Asking' : 'Ask'}
            </Button>
            <Key>⌘↵</Key>
          </div>
        </form>
        {earlier.length > 0 && (
          <div className="mt-8">
            <h2 className="mb-1.5 font-semibold">Asked before</h2>
            <ul>
              {earlier.map((r, i) => (
                <li key={runs.length - i}>
                  <button
                    type="button"
                    className="flex w-full items-baseline justify-between gap-3 border-b border-line py-1.5 text-left hover:bg-line/40"
                    onClick={() => {
                      setQuery(r.query);
                      setWhen(r.as_of.slice(0, 10));
                      void ask(r.query, r.as_of.slice(0, 10));
                    }}
                  >
                    <span className="truncate font-serif">{r.query}</span>
                    {r.answer && <span className="num shrink-0 text-sm text-ink-3">{millis(r.answer.elapsed_ms)} ms</span>}
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
      <div className="px-8 pt-6 pb-12 lg:overflow-y-auto" aria-live="polite">
        {!last && <p className="mt-12 text-lg text-ink-3">The answer, its evidence and its rules appear here.</p>}
        {last?.error ? <Problem error={last.error} /> : null}
        {last?.answer && <Answer run={last} answer={last.answer} open={(ref) => route.set({ m: ref })} busy={busy} />}
      </div>
    </div>
  );
}

function Answer({ run, answer: a, open, busy }: { run: Run; answer: Recall; open: (ref: string) => void; busy: boolean }) {
  const status = a.answer_status ?? '';
  const [tone, title, said] = VERDICT[status] ?? ['past', status ? words(status) : 'Not judged', ''];
  const unchecked = a.degraded?.some((d) => d.startsWith('verifier'));
  const found = a.memories ?? [];
  const objecting = new Set(a.conflicts?.map((c) => c.rule));
  const rules = (a.rules ?? []).filter((r) => !objecting.has(r.ref));
  const best = Math.max(...found.map((m) => m.score ?? 0), 1e-9);
  return (
    <div className={cx('max-w-3xl transition-opacity', busy && 'opacity-60')}>
      <p className="belief text-ink-2">
        {run.query}
        {run.as_of && <span className="font-sans text-base text-ink-3"> as of {date(run.as_of)}</span>}
      </p>
      <h2 className="mt-3 text-2xl font-semibold">
        <Mark tone={unchecked ? 'past' : tone}>{unchecked ? 'Not checked' : title}</Mark>
      </h2>
      <p className="mt-1 text-ink-2">
        {unchecked ? 'The answer check did not run, so these are matches, not evidence.' : said}
        {a.abstain_reason && ` Reason: ${words(a.abstain_reason)}.`}
      </p>
      <dl className="mt-5 flex flex-wrap gap-x-10 gap-y-3 border-y border-line py-3">
        <Fact name="Took">
          <span className="num">{millis(a.elapsed_ms)}</span> ms
        </Fact>
        <Fact name="Parts missing">{a.degraded?.length ? <Mark tone="warn">{a.degraded.map(words).join(', ')}</Mark> : 'none'}</Fact>
        <Fact name="Tokens">
          <span className="num">{a.tokens ?? 0}</span>
        </Fact>
        {a.truncated ? <Fact name="Left out for space">{plural(a.dropped ?? 0, 'memory', 'memories')}</Fact> : null}
      </dl>
      {a.conflicts?.length ? (
        <Block title="Rules that object">
          {a.conflicts.map((c) => (
            <p key={c.rule} className="border-l-2 border-bad py-1 pl-3">
              {c.rule_text}
            </p>
          ))}
        </Block>
      ) : null}
      {found.length > 0 && (
        <Block title="Memories, best first">
          <ol>
            {found.map((m) => (
              <li key={m.id} className="border-b border-line">
                <button type="button" onClick={() => open(m.ref)} className="grid w-full grid-cols-[1fr_7rem] gap-6 py-2.5 text-left hover:bg-line/40">
                  <span>
                    <span className="belief block">{m.text}</span>
                    <span className="text-sm text-ink-3">
                      {m.kind}, since {date(m.valid_from)}
                      {m.session && `, from “${m.session}”`}
                      {m.feedback && `, marked ${m.feedback.verdict} before`}
                    </span>
                  </span>
                  <span className="self-center" title="How strongly it matched, against the best">
                    <span className="num block text-right text-sm">{(m.score ?? 0).toFixed(3)}</span>
                    <span className="mt-1 block h-1 rounded-sm bg-line">
                      <span className="block h-1 rounded-sm bg-ink-2" style={{ width: `${(100 * (m.score ?? 0)) / best}%` }} />
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ol>
        </Block>
      )}
      {rules.length > 0 && (
        <Block title="Rules that apply">
          {rules.map((r) => (
            <button key={r.ref} type="button" onClick={() => open(r.ref)} className="flex w-full items-baseline gap-4 border-b border-line py-2 text-left hover:bg-line/40">
              <span className="w-20 shrink-0 text-sm">
                <Mark tone={r.polarity === 'forbid' ? 'bad' : 'plain'}>{r.polarity === 'forbid' ? 'forbids' : 'requires'}</Mark>
              </span>
              <span className="belief">{r.text}</span>
            </button>
          ))}
        </Block>
      )}
      {a.evidence?.length ? (
        <Block title="From conversations">
          {a.evidence.map((e) => (
            <blockquote key={`${e.episode} ${e.seq}`} className="mb-3 border-l-2 border-line-strong pl-3">
              <p className="belief">{e.text}</p>
              <footer className="text-sm text-ink-3">said {date(e.at)}</footer>
            </blockquote>
          ))}
        </Block>
      ) : null}
    </div>
  );
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div>
      <dt className="text-sm text-ink-3">{name}</dt>
      <dd>{children}</dd>
    </div>
  );
}

function Block({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mt-8">
      <h3 className="mb-2 font-semibold">{title}</h3>
      {children}
    </section>
  );
}
