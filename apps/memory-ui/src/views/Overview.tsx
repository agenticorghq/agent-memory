import { type ReactNode, useRef, useState } from 'react';
import type { ViewProps } from '../App';
import { api, type Overview as Data } from '../api';
import { ago, count, millis, share, words } from '../format';
import { Choice, Empty, Mark, Problem, type Tone, cx, fill, useLoad } from '../ui';

const WINDOWS: [string, string][] = [
  ['1h', '1 hour'],
  ['24h', '24 hours'],
  ['7d', '7 days'],
];
/** The Recall goals of the release (START_HERE.md). */
const GOAL = { p50: 25, p95: 75 };

export function Overview({ route, session, version }: ViewProps) {
  const since = route.get('since') || '24h';
  const [scope, setScope] = useState<'all' | 'one'>('all');
  const focus = scope === 'one' ? route.get('agent') || null : null;
  const banks = useRef<{ version: number; rows: Data['banks'] } | null>(null);
  const [beat, setBeat] = useState(0);
  const { data, error, reload } = useLoad(`${since} ${focus} ${version} ${beat}`, async (s) => {
    const kept = banks.current?.version === version ? banks.current.rows : null;
    const o = await api.overview(since, focus, s, kept !== null);
    if (kept) o.banks = kept;
    else banks.current = { version, rows: o.banks };
    // Live: ask again while the page is looked at.
    const again = setTimeout(() => (document.hidden ? undefined : setBeat((b) => b + 1)), 10_000);
    s.addEventListener('abort', () => clearTimeout(again));
    return o;
  });
  if (error && !data)
    return (
      <div className="p-7">
        <Problem error={error} retry={reload} />
      </div>
    );
  if (!data) return null;
  return (
    <div className="h-full overflow-y-auto px-7 pt-6 pb-12">
      <header className="flex flex-wrap items-center gap-3">
        <h1 className="mr-auto text-xl font-semibold">Overview</h1>
        {session.role === 'admin' && data.banks.length > 1 && (
          <Choice
            label="Banks"
            options={[
              ['all', 'Every bank'],
              ['one', 'This bank'],
            ]}
            value={scope}
            onChange={setScope}
          />
        )}
        <Choice label="Window" options={WINDOWS} value={since} onChange={(v) => route.set({ since: v })} />
      </header>
      <Figures data={data} focus={focus} />
      <section className="mt-10 grid gap-x-14 gap-y-10 lg:grid-cols-2">
        <Reasons
          title="Why recall held back"
          about="Questions the bank could not answer with evidence."
          rows={data.usage?.abstain_reasons ?? held(data.usage?.answer_status)}
          none={data.usage ? 'Recall held nothing back in this window.' : NO_LOG}
        />
        <Reasons
          title="Why recall ran degraded"
          about="A part was late or missing, so Recall answered without it."
          rows={data.usage?.degraded_reasons}
          none={data.usage ? 'Recall ran with all its parts in this window.' : NO_LOG}
        />
      </section>
      <Banks data={data} open={(agent) => route.open('memories', { agent })} />
      <Parts data={data} />
    </div>
  );
}

const NO_LOG = 'Set [dogfood] log = true on the server to count this over time.';

/** Everything but an answer, until the server says why it abstained. */
function held(status: Record<string, number> | undefined) {
  return status && Object.fromEntries(Object.entries(status).filter(([k]) => k !== 'answerable' && k !== 'answered'));
}

function Figures({ data, focus }: { data: Data; focus: string | null }) {
  const u = data.usage;
  const verb = data.status.metrics?.verbs?.find((v) => v.verb === 'Recall');
  const [p50, p95] = u ? [u.latency_ms.p50, u.latency_ms.p95] : [verb?.p50_ms, verb?.p95_ms];
  const banks = focus ? data.banks.filter((b) => b.agent_id === focus) : data.banks;
  const sum = (k: 'active' | 'episodes') => banks.reduce((n, b) => n + b.counts[k], 0);
  const status = u?.answer_status ?? {};
  const answered = (status.answerable ?? 0) + (status.answered ?? 0);
  const judged = Object.values(status).reduce((a, b) => a + b, 0);
  const rss = Number(data.status.metrics?.curator?.process_rss_bytes ?? 0);
  const goal = (v: number | null | undefined, limit: number): [Tone, string] | undefined =>
    v === null || v === undefined ? undefined : v < limit ? ['ok', `under ${limit} ms`] : ['warn', `over ${limit} ms`];
  return (
    <dl className="mt-6 grid grid-cols-2 border-y border-line sm:grid-cols-4 xl:grid-cols-8">
      <Figure name="Recall p50" value={millis(p50)} unit="ms" note={goal(p50, GOAL.p50)} />
      <Figure name="Recall p95" value={millis(p95)} unit="ms" note={goal(p95, GOAL.p95)} />
      <Figure
        name="Degraded"
        value={u ? share(u.degraded, u.recalls) : '–'}
        note={u && u.recalls ? [u.degraded ? 'warn' : 'ok', `${count(u.degraded)} of ${count(u.recalls)}`] : undefined}
      />
      <Figure name="Answerable" value={share(answered, judged)} note={judged ? ['past', `${count(status.abstain ?? 0)} held back`] : undefined} />
      <Figure name="Current memories" value={count(sum('active'))} />
      <Figure name="Episodes" value={count(sum('episodes'))} />
      <Figure name="Memory in use" value={rss ? count(Math.round(rss / 1048576)) : '–'} unit="MiB" />
      <Figure name="SIMD lanes" value={data.simd_lanes ? String(data.simd_lanes) : '–'} note={data.simd_lanes ? undefined : ['past', 'no model built in']} />
    </dl>
  );
}

function Figure({ name, value, unit, note }: { name: string; value: string; unit?: string; note?: [Tone, string] }) {
  return (
    <div className="border-line py-4 pr-3 xl:[&:not(:first-child)]:border-l xl:[&:not(:first-child)]:pl-4">
      <dt className="text-sm text-ink-2">{name}</dt>
      <dd className="num mt-1 text-2xl">
        {value}
        {unit && value !== '–' && <span className="ml-1 text-sm text-ink-3">{unit}</span>}
      </dd>
      {note && (
        <dd className="mt-1 text-xs">
          <Mark tone={note[0]}>{note[1]}</Mark>
        </dd>
      )}
    </div>
  );
}

function Reasons({ title, about, rows, none }: { title: string; about: string; rows?: Record<string, number>; none: string }) {
  const sorted = Object.entries(rows ?? {}).sort((a, b) => b[1] - a[1]);
  const top = sorted[0]?.[1] ?? 1;
  return (
    <div>
      <h2 className="font-semibold">{title}</h2>
      <p className="text-ink-2">{about}</p>
      {sorted.length ? (
        <table className="mt-3 w-full">
          <tbody>
            {sorted.map(([reason, n]) => (
              <tr key={reason}>
                <th scope="row" className="w-56 py-1 pr-4 text-left font-normal">
                  {words(reason)}
                </th>
                <td className="py-1">
                  <span className={cx('block h-2 rounded-r', fill('past'))} style={{ width: `max(3px, ${(100 * n) / top}%)` }} />
                </td>
                <td className="num w-16 py-1 text-right">{count(n)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <p className="mt-3 text-ink-3">{none}</p>
      )}
    </div>
  );
}

function Banks({ data, open }: { data: Data; open: (agent: string) => void }) {
  const head = 'border-b border-line pb-2 text-sm font-normal text-ink-3';
  const n = (v: number, tone?: Tone): ReactNode => <span className={cx('num', !v && 'text-ink-3')}>{v && tone ? <Mark tone={tone}>{count(v)}</Mark> : count(v)}</span>;
  if (!data.banks.length)
    return (
      <Empty title="No memory banks yet">
        Create one with <code className="num">agent-memoryd agent create</code>.
      </Empty>
    );
  return (
    <section className="mt-12 overflow-x-auto">
      <h2 className="font-semibold">Memory banks</h2>
      <table className="mt-3 w-full text-right">
        <thead>
          <tr>
            <th className={cx(head, 'text-left')}>Agent</th>
            {['Current', 'Rules', 'Replaced', 'Conflicts', 'Retired', 'Episodes', 'Last used'].map((h) => (
              <th key={h} className={cx(head, 'pl-6')}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data.banks.map((b) => (
            <tr key={b.agent_id} onClick={() => open(b.agent_id)} className="cursor-pointer border-b border-line hover:bg-line/40">
              <td className="py-2.5 text-left">
                <button type="button" className="font-medium">
                  {b.display_name || b.agent_id}
                </button>
                <span className="num ml-3 text-sm text-ink-3">{b.agent_id}</span>
              </td>
              <td>{n(b.counts.active)}</td>
              <td>{n(b.counts.rules)}</td>
              <td>{n(b.counts.superseded)}</td>
              <td>{n(b.counts.conflicts, 'warn')}</td>
              <td>{n(b.counts.retired)}</td>
              <td>{n(b.counts.episodes)}</td>
              <td className="pl-6 whitespace-nowrap text-ink-2">{ago(b.last_used_at)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

/** What the server runs, and how each operation has done since it started. */
function Parts({ data }: { data: Data }) {
  const verbs = data.status.metrics?.verbs ?? [];
  const tone = (s: string): Tone => (/ready|loaded|warm/.test(s) ? 'ok' : /fail|error|unavail/.test(s) ? 'bad' : 'past');
  return (
    <section className="mt-12 grid gap-x-14 gap-y-10 lg:grid-cols-2">
      <div>
        <h2 className="font-semibold">Operations since the server started</h2>
        {verbs.length ? (
          <table className="mt-3 w-full text-right">
            <thead className="text-sm text-ink-3">
              <tr className="[&>th]:border-b [&>th]:border-line [&>th]:pb-2 [&>th]:font-normal">
                <th className="text-left">Operation</th>
                <th>Calls</th>
                <th>Errors</th>
                <th>p50 ms</th>
                <th>p95 ms</th>
              </tr>
            </thead>
            <tbody className="num">
              {verbs.map((v) => (
                <tr key={v.verb} className="border-b border-line [&>td]:py-1.5">
                  <td className="text-left font-sans tracking-normal">{v.verb}</td>
                  <td>{count(Number(v.calls))}</td>
                  <td className={Number(v.errors) ? 'text-bad' : 'text-ink-3'}>{count(Number(v.errors ?? 0))}</td>
                  <td>{millis(v.p50_ms)}</td>
                  <td>{millis(v.p95_ms)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <p className="mt-3 text-ink-3">No agent has called yet.</p>
        )}
      </div>
      <div>
        <h2 className="font-semibold">Models</h2>
        <dl className="mt-3">
          {Object.entries(data.models).map(([part, state]) => (
            <div key={part} className="flex justify-between border-b border-line py-1.5">
              <dt>{{ embedder: 'Search by meaning', verifier: 'Answer check', curator: 'Background learning' }[part] ?? part}</dt>
              <dd>
                <Mark tone={tone(state)}>{words(state)}</Mark>
              </dd>
            </div>
          ))}
          <div className="flex justify-between py-1.5">
            <dt>Waiting to be processed</dt>
            <dd className="num">{count(Number(data.status.pending ?? 0))}</dd>
          </div>
        </dl>
      </div>
    </section>
  );
}
