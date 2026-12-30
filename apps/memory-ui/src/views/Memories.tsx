import { useEffect, useMemo, useRef, useState } from 'react';
import type { ViewProps } from '../App';
import { api, type Kind, type Memory, type MemoryPage, type Show } from '../api';
import { date, ms, plural } from '../format';
import type { Route } from '../route';
import { Axis, Life, Needle, type Span, spanOf } from '../Timeline';
import { Button, Choice, Diff, Empty, Mark, Problem, ThreadName, cx, rivals, standing, useLoad, useSettled } from '../ui';

const SHOWS: [Show, string][] = [
  ['active', 'Current'],
  ['superseded', 'Replaced'],
  ['conflict', 'Conflicts'],
  ['retired', 'Retired'],
  ['all', 'All'],
];
const KINDS: Kind[] = ['fact', 'preference', 'event', 'lesson', 'observation', 'rule'];
const NONE: Record<Show, [string, string]> = {
  active: ['Nothing is remembered here yet', 'What the agent learns appears here as soon as it is written.'],
  superseded: ['No belief has been replaced', 'When a newer fact replaces an older one, the older one is kept here with both dates.'],
  conflict: ['Nothing contradicts anything', 'Two memories that cannot both be true appear here side by side.'],
  retired: ['Nothing has been retired', 'Forgotten and withdrawn memories are listed here until they are purged.'],
  all: ['This bank is empty', 'What the agent learns appears here as soon as it is written.'],
};

export function Memories({ route, agent, version }: ViewProps) {
  const show = (route.get('status') || 'active') as Show;
  const at = route.get('as_of');
  const query = { kind: route.get('kind'), status: show, q: route.get('q'), as_of: at, entity: route.get('entity') };
  const key = JSON.stringify([agent, query, version]);
  const { data, error, stale, reload } = useLoad(key, (s) => api.memories(agent, query, s));
  const [more, setMore] = useState<{ key: string; pages: MemoryPage[] }>({ key, pages: [] });
  const pages = more.key === key ? more.pages : [];
  const rows = useMemo(() => [...(data?.memories ?? []), ...pages.flatMap((p) => p.memories)], [data, pages.length]);
  const next = pages.length ? pages[pages.length - 1].next_cursor : data?.next_cursor;
  const loadMore = () => api.memories(agent, { ...query, cursor: next }).then((p) => setMore({ key, pages: [...pages, p] }));

  // The axis keeps the widest span seen, so that it stands still while the handle moves.
  const now = useRef(Date.now()).current;
  const widest = useRef<Span | null>(null);
  const span = useMemo(() => {
    const s = spanOf(rows, now);
    const w = widest.current;
    widest.current = w ? { from: Math.min(w.from, s.from), to: Math.max(w.to, s.to), now } : rows.length ? s : null;
    return widest.current ?? s;
  }, [rows, now]);
  const asOf = at ? ms(at) : null;
  const travel = (t: number | null) => route.set({ as_of: t === null ? null : new Date(t).toISOString() });

  const pairs = useMemo(() => (show === 'conflict' ? pairUp(rows) : []), [rows, show]);
  const filtered = Boolean(query.q || query.kind || query.entity || at);
  return (
    <div className="flex h-full flex-col">
      <header className="flex flex-wrap items-center gap-x-4 gap-y-3 px-7 pt-6 pb-3">
        <h1 className="mr-auto text-xl font-semibold">
          Memories
          {data && <span className="num ml-3 text-base font-normal text-ink-3">{plural(data.total, 'match', 'matches')}</span>}
        </h1>
        <Filters route={route} show={show} />
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto" tabIndex={-1}>
        <div className="sticky top-0 z-10 border-b border-line bg-panel px-7">
          <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,24rem)] gap-8 max-lg:grid-cols-1">
            <p className="flex items-end gap-3 pb-1.5 text-ink-2 max-lg:hidden">
              {asOf ? (
                <>
                  What was true on {date(asOf)}
                  <button type="button" className="text-ink underline underline-offset-2" onClick={() => travel(null)}>
                    Back to now
                  </button>
                </>
              ) : (
                <span className="text-ink-3">Drag the date to see what was true at another time</span>
              )}
            </p>
            <Axis span={span} at={asOf} onChange={travel} />
          </div>
        </div>
        {error ? (
          <div className="px-7 py-6">
            <Problem error={error} retry={reload} />
          </div>
        ) : null}
        <div className={cx('px-7 pb-10 transition-opacity', stale && data && 'opacity-60')}>
          {data && !rows.length && (
            <Empty title={filtered ? 'Nothing matches' : NONE[show][0]}>{filtered ? 'Loosen a filter, or move the date.' : NONE[show][1]}</Empty>
          )}
          {show === 'conflict' ? (
            <Pairs pairs={pairs} route={route} />
          ) : (
            <Rows rows={rows} span={span} at={asOf} route={route} />
          )}
          {next && (
            <Button className="mt-5" onClick={loadMore}>
              Show more
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

function Filters({ route, show }: { route: Route; show: Show }) {
  const [text, setText] = useState(route.get('q'));
  const entity = route.get('entity');
  useSettled(text, 200, (q) => route.set({ q }, true));
  return (
    <div className="flex flex-wrap items-center gap-2">
      <input
        type="search"
        aria-label="Filter by words"
        placeholder="Filter by words"
        value={text}
        onChange={(e) => setText(e.target.value)}
        className="field w-52"
      />
      <select aria-label="Kind" className="field" value={route.get('kind')} onChange={(e) => route.set({ kind: e.target.value })}>
        <option value="">Every kind</option>
        {KINDS.map((k) => (
          <option key={k} value={k}>
            {k[0].toUpperCase() + k.slice(1)}s
          </option>
        ))}
      </select>
      {entity && (
        <Button onClick={() => route.set({ entity: null })} title="Show memories about anything">
          About {route.get('name') || entity} <span aria-hidden>×</span>
        </Button>
      )}
      <Choice label="Standing" options={SHOWS} value={show} onChange={(v) => route.set({ status: v === 'active' ? null : v })} />
    </div>
  );
}

function Rows({ rows, span, at, route }: { rows: Memory[]; span: Span; at: number | null; route: Route }) {
  const list = useRef<HTMLUListElement>(null);
  // j and k walk the list; Enter opens, as on any focused button.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.key !== 'j' && e.key !== 'k') || (e.target as HTMLElement).closest?.('input, select, textarea, dialog')) return;
      const all = [...(list.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])];
      const i = all.indexOf(document.activeElement as HTMLElement);
      all[Math.min(all.length - 1, Math.max(0, i + (e.key === 'j' ? 1 : -1)))]?.focus();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  const opened = route.get('m');
  return (
    <ul ref={list}>
      {rows.map((m) => (
        <li key={m.id} className="border-b border-line">
          <button
            type="button"
            data-row
            onClick={() => route.set({ m: m.ref })}
            className={cx(
              '-mx-3 grid w-[calc(100%+1.5rem)] grid-cols-[minmax(0,1fr)_minmax(0,24rem)] gap-8 rounded-md px-3 text-left hover:bg-line/40 max-lg:grid-cols-1 max-lg:gap-0 focus-visible:outline-offset-[-2px]',
              opened === m.ref && 'bg-line/60',
            )}
          >
            <span className="py-3">
              <Belief of={then(m, at)} />
              <Facts of={then(m, at)} />
            </span>
            <span className="relative block max-lg:h-4">
              <Life of={m} span={span} />
              {at !== null && <Needle span={span} at={at} className="inset-y-0" />}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}

/** A memory as it stood at `t`: what came later is not said of it yet. */
function then(m: Memory, t: number | null): Memory {
  if (t === null) return m;
  const by = (n: { valid_from: string }) => ms(n.valid_from) <= t;
  return { ...m, valid_to: m.valid_to && ms(m.valid_to) <= t ? m.valid_to : undefined, superseded_by: m.superseded_by.filter(by), contradicts: rivals(m.contradicts.filter(by), t) };
}

/** The statement, and what it replaced or was replaced by, in whole or in part. */
function Belief({ of: m }: { of: Memory }) {
  const old = m.supersedes.filter((n) => !n.partial).at(-1);
  const newer = m.superseded_by.find((n) => !n.partial);
  if (newer)
    return (
      <span className="belief block">
        <Diff before={m.text} after={newer.text} />
      </span>
    );
  return (
    <span className="belief block">
      {old ? <Diff before={old.text} after={m.text} /> : m.text}
      {m.superseded_by.filter((n) => n.partial).map((n) => (
        <span key={n.ref} className="block text-sm text-ink-3">Partly updated by: {n.text}</span>
      ))}
      {m.supersedes.filter((n) => n.partial).map((n) => (
        <span key={n.ref} className="block text-sm text-ink-3">Updates part of: {n.text}</span>
      ))}
    </span>
  );
}

function Facts({ of: m }: { of: Memory }) {
  const s = standing(m);
  return (
    <span className="mt-1 flex flex-wrap gap-x-4 gap-y-0.5 text-sm text-ink-3">
      <Mark tone={s.tone}>{s.word}</Mark>
      <span>{m.kind}</span>
      {m.pinned && <span className="text-ink">pinned</span>}
      <span>since {date(m.valid_from)}</span>
      {m.session && <ThreadName of={m.session} />}
    </span>
  );
}

/** Each contradiction once, newest side on the right. */
function pairUp(rows: Memory[]) {
  const seen = new Set<string>();
  const out: { a: Side; b: Side }[] = [];
  for (const m of rows)
    for (const other of rivals(m.contradicts)) {
      const key = [m.ref, other.ref].sort().join(' ');
      if (seen.has(key)) continue;
      seen.add(key);
      const [a, b] = [m, other].sort((x, y) => ms(x.valid_from) - ms(y.valid_from));
      out.push({ a, b });
    }
  return out;
}
type Side = { ref: string; text: string; valid_from: string; recorded_at: string };

function Pairs({ pairs, route }: { pairs: { a: Side; b: Side }[]; route: Route }) {
  return (
    <ul>
      {pairs.map(({ a, b }) => (
        <li key={`${a.ref} ${b.ref}`} className="border-b border-line py-5">
          <div className="grid grid-cols-[1fr_auto_1fr] items-stretch gap-4 max-md:grid-cols-1">
            {[a, b].map((side, i) => (
              <button
                key={side.ref}
                type="button"
                data-row
                onClick={() => route.set({ m: side.ref })}
                className={cx('rounded-md border border-line bg-raised p-4 text-left hover:border-ink-3', i > 0 && 'md:order-3')}
              >
                <span className="belief block">{side.text}</span>
                <span className="mt-2 block text-sm text-ink-3">since {date(side.valid_from)}</span>
              </button>
            ))}
            <span className="order-2 self-center text-warn max-md:order-none">contradicts</span>
          </div>
        </li>
      ))}
    </ul>
  );
}
