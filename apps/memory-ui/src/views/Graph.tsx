import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, type SimulationNodeDatum } from 'd3-force';
import { type PointerEvent, useEffect, useMemo, useRef, useState } from 'react';
import type { ViewProps } from '../App';
import { api, type Dossier as About, type GraphData, type GraphEdge, type GraphNode } from '../api';
import { count, date, plural, words } from '../format';
import type { Route } from '../route';
import { Button, Empty, Mark, Problem, Time, cx, useLoad } from '../ui';

type Placed = GraphNode & SimulationNodeDatum & { x: number; y: number; r: number };
interface Look {
  x: number;
  y: number;
  k: number;
}

const EDGE: Record<GraphEdge['type'], { stroke: string; width: number; dash?: string; name: string }> = {
  relates_to: { stroke: 'var(--ink-3)', width: 1.4, name: 'related' },
  mentions: { stroke: 'var(--line-strong)', width: 1, name: 'named together' },
  supersedes: { stroke: 'var(--warn)', width: 1.6, dash: '5 4', name: 'replaced' },
  contradicts: { stroke: 'var(--bad)', width: 2, name: 'contradicts' },
};

/** Settles the graph once; the same bank always gets the same picture. */
function layout(g: GraphData): Placed[] {
  const nodes = g.nodes.map((n) => ({ ...n, r: 5 + 3.2 * Math.sqrt(n.memory_count) }) as Placed);
  const links = g.edges.map((e) => ({ source: e.from, target: e.to, strong: e.type !== 'mentions' }));
  forceSimulation(nodes)
    .force('link', forceLink<Placed, (typeof links)[number]>(links).id((n) => n.ref).distance((l) => (l.strong ? 95 : 130)).strength((l) => (l.strong ? 0.5 : 0.12)))
    .force('charge', forceManyBody().strength(-340).distanceMax(600))
    .force('collide', forceCollide<Placed>((n) => n.r + 14))
    .force('x', forceX().strength(0.05))
    .force('y', forceY().strength(0.07))
    .stop()
    .tick(320);
  return nodes;
}

export function Graph({ route, agent, version }: ViewProps) {
  const { data, error, reload } = useLoad(`${agent} ${version}`, (s) => api.graph(agent, 150, s));
  const nodes = useMemo(() => (data ? layout(data) : []), [data]);
  const chosen = route.get('n');
  return (
    <div className="grid h-full grid-cols-[minmax(0,1fr)_24rem] max-lg:grid-cols-1 max-lg:grid-rows-[60%_1fr]">
      <div className="relative min-h-0">
        <header className="pointer-events-none absolute inset-x-7 top-6 z-10">
          <h1 className="text-xl font-semibold">Graph</h1>
          {data && data.nodes.length > 0 && (
            <p className="mt-0.5 text-ink-2">
              {plural(nodes.length, 'thing')} named in {plural(data.sampled_memories, 'memory', 'memories')}
              {data.sampled_memories < data.total_memories && `, the newest of ${count(data.total_memories)}`}
            </p>
          )}
        </header>
        {error ? (
          <div className="px-7 pt-24">
            <Problem error={error} retry={reload} />
          </div>
        ) : null}
        {data && !nodes.length && (
          <div className="px-7 pt-16">
            <Empty title="No names yet">People, services and places appear here once memories name them.</Empty>
          </div>
        )}
        {data && nodes.length > 0 && <Picture data={data} nodes={nodes} chosen={chosen} choose={(n) => route.set({ n })} />}
      </div>
      <div className="min-h-0 overflow-y-auto border-line px-6 pt-6 pb-10 max-lg:border-t lg:border-l">
        {chosen ? <Dossier key={chosen} agent={agent} entity={chosen} route={route} /> : <Names nodes={nodes} choose={(n) => route.set({ n })} />}
      </div>
    </div>
  );
}

function Picture({ data, nodes, chosen, choose }: { data: GraphData; nodes: Placed[]; chosen: string; choose: (n: string | null) => void }) {
  const svg = useRef<SVGSVGElement>(null);
  const [look, setLook] = useState<Look>({ x: 0, y: 0, k: 1 });
  const [over, setOver] = useState('');
  const grip = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const at = useMemo(() => new Map(nodes.map((n) => [n.ref, n])), [nodes]);

  const fit = useMemo(
    () => () => {
      const box = svg.current!.getBoundingClientRect();
      const xs = nodes.flatMap((n) => [n.x - n.r - 40, n.x + n.r + 40]);
      const ys = nodes.flatMap((n) => [n.y - n.r - 12, n.y + n.r + 24]);
      const [l, r, t, b] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
      const top = 70;
      const k = Math.min(1.6, box.width / (r - l), (box.height - top - 50) / (b - t));
      setLook({ k, x: box.width / 2 - (k * (l + r)) / 2, y: top + (box.height - top - 50) / 2 - (k * (t + b)) / 2 });
    },
    [nodes],
  );
  useEffect(fit, [fit]);

  const zoom = (by: number, px?: number, py?: number) =>
    setLook((v) => {
      const box = svg.current!.getBoundingClientRect();
      const [cx0, cy0] = [px ?? box.width / 2, py ?? box.height / 2];
      const k = Math.min(5, Math.max(0.15, v.k * by));
      return { k, x: cx0 - ((cx0 - v.x) * k) / v.k, y: cy0 - ((cy0 - v.y) * k) / v.k };
    });
  // React's wheel listener is passive, and this one must stop the page from scrolling.
  useEffect(() => {
    const el = svg.current!;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const box = el.getBoundingClientRect();
      zoom(Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)), e.clientX - box.left, e.clientY - box.top);
    };
    el.addEventListener('wheel', wheel, { passive: false });
    return () => el.removeEventListener('wheel', wheel);
  }, []);
  const move = (e: PointerEvent) => {
    const g = grip.current;
    if (!g) return;
    const [dx, dy] = [e.clientX - g.x, e.clientY - g.y];
    if (!g.moved && Math.hypot(dx, dy) < 4) return;
    if (!g.moved) svg.current!.setPointerCapture(e.pointerId);
    grip.current = { x: e.clientX, y: e.clientY, moved: true };
    setLook((v) => ({ ...v, x: v.x + dx, y: v.y + dy }));
  };

  const focus = over || chosen;
  const near = useMemo(() => {
    const set = new Set([focus]);
    for (const e of data.edges) {
      if (e.from === focus) set.add(e.to);
      if (e.to === focus) set.add(e.from);
    }
    return set;
  }, [data, focus]);
  const named = useMemo(() => readable(nodes, look.k, near, focus), [nodes, look.k, near, focus]);
  const arcs = useMemo(() => bend(data.edges), [data]);
  const kinds = (Object.keys(EDGE) as GraphEdge['type'][]).filter((k) => arcs.some(({ e }) => e.type === k));
  return (
    <>
      <svg
        ref={svg}
        className="size-full cursor-grab touch-none active:cursor-grabbing"
        role="group"
        aria-label="Names and how they are connected"
        onPointerDown={(e) => (grip.current = { x: e.clientX, y: e.clientY, moved: false })}
        onPointerMove={move}
        onPointerUp={(e) => {
          if (grip.current && !grip.current.moved && e.target === svg.current) choose(null);
          grip.current = null;
        }}
        onPointerCancel={() => (grip.current = null)}
      >
        <g transform={`translate(${look.x} ${look.y}) scale(${look.k})`}>
          {arcs.map(({ e, curve }, i) => {
            const [a, b] = [at.get(e.from)!, at.get(e.to)!];
            const [mx, my] = [(a.x + b.x) / 2 - (b.y - a.y) * curve, (a.y + b.y) / 2 + (b.x - a.x) * curve];
            const s = EDGE[e.type];
            const lit = focus && (e.from === focus || e.to === focus);
            return (
              <g key={i} opacity={focus && !lit ? 0.18 : 1}>
                <path d={`M${a.x} ${a.y}Q${mx} ${my} ${b.x} ${b.y}`} fill="none" stroke={s.stroke} strokeWidth={s.width + Math.min(2, (e.weight - 1) * 0.4)} strokeDasharray={s.dash} vectorEffect="non-scaling-stroke" />
                {lit && e.label && (
                  <text x={(a.x + b.x) / 4 + mx / 2} y={(a.y + b.y) / 4 + my / 2} textAnchor="middle" fontSize={11 / look.k} className="fill-ink-2 stroke-panel [paint-order:stroke]" strokeWidth={4 / look.k}>
                    {words(e.label).toLowerCase()}
                  </text>
                )}
              </g>
            );
          })}
          {nodes.map((n) => (
            <g
              key={n.ref}
              role="button"
              tabIndex={0}
              aria-label={`${n.name}, ${plural(n.memory_count, 'memory', 'memories')}${n.conflicts ? `, ${plural(n.conflicts, 'conflict')}` : ''}`}
              aria-pressed={chosen === n.ref}
              opacity={focus && !near.has(n.ref) ? 0.25 : 1}
              onPointerEnter={() => setOver(n.ref)}
              onPointerLeave={() => setOver('')}
              onFocus={() => setOver(n.ref)}
              onBlur={() => setOver('')}
              onClick={() => choose(n.ref)}
              onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), choose(n.ref))}
              className="outline-none [&:focus-visible>circle:first-child]:stroke-ink"
            >
              <circle cx={n.x} cy={n.y} r={n.r + 5} fill="transparent" stroke={chosen === n.ref ? 'var(--ink)' : 'transparent'} strokeWidth={1.5 / look.k} />
              <circle cx={n.x} cy={n.y} r={n.r} fill={n.is_self ? 'var(--ok)' : 'var(--ink-2)'} stroke={n.conflicts ? 'var(--warn)' : 'var(--panel)'} strokeWidth={n.conflicts ? 3.5 : 2} />
              {named.has(n.ref) && (
                <text x={n.x} y={n.y + n.r + 14 / look.k} textAnchor="middle" fontSize={13 / look.k} fontWeight={n.memory_count > 3 ? 600 : 400} className="fill-ink stroke-panel [paint-order:stroke]" strokeWidth={4 / look.k}>
                  {n.name}
                </text>
              )}
            </g>
          ))}
        </g>
      </svg>
      <ul className="pointer-events-none absolute bottom-5 left-7 flex flex-wrap gap-x-5 text-sm text-ink-2">
        {kinds.map((k) => (
          <li key={k} className="flex items-center gap-2">
            <svg width="22" height="6" aria-hidden>
              <line x1="0" y1="3" x2="22" y2="3" stroke={EDGE[k].stroke} strokeWidth="2" strokeDasharray={EDGE[k].dash} />
            </svg>
            {EDGE[k].name}
          </li>
        ))}
      </ul>
      <div className="absolute right-5 bottom-4 flex gap-1.5">
        <Button onClick={() => zoom(1 / 1.35)} aria-label="Zoom out">
          −
        </Button>
        <Button onClick={() => zoom(1.35)} aria-label="Zoom in">
          +
        </Button>
        <Button onClick={fit}>Fit</Button>
      </div>
    </>
  );
}

/** Which names fit at this zoom: the most mentioned first, and never one over another. */
function readable(nodes: Placed[], k: number, near: Set<string>, focus: string): Set<string> {
  const boxes: [number, number, number, number][] = [];
  const out = new Set<string>();
  const rank = (n: Placed) => (focus && near.has(n.ref) ? 1e6 : 0) + n.memory_count;
  for (const n of [...nodes].sort((a, b) => rank(b) - rank(a))) {
    const w = n.name.length * 3.6 + 4;
    const [x, y] = [n.x * k, (n.y + n.r) * k + 10];
    const box: [number, number, number, number] = [x - w, y - 9, x + w, y + 9];
    if (n.ref !== focus && boxes.some((b) => b[0] < box[2] && box[0] < b[2] && b[1] < box[3] && box[1] < b[3])) continue;
    boxes.push(box);
    out.add(n.ref);
  }
  return out;
}

/** Edges between the same two names are fanned out so that each is seen. */
function bend(edges: GraphEdge[]) {
  const groups = Map.groupBy(edges, (e) => [e.from, e.to].sort().join(' '));
  return [...groups.values()].flatMap((all) => {
    // Being named together says nothing more about two names that are also related.
    const told = all.filter((e) => e.type !== 'mentions');
    const g = told.length ? told : all;
    return g.map((e, i) => ({ e, curve: (i - (g.length - 1) / 2) * 0.22 * (e.from < e.to ? 1 : -1) }));
  });
}

/** The same graph as a list, for reading and for keyboards. */
function Names({ nodes, choose }: { nodes: Placed[]; choose: (n: string) => void }) {
  const [text, setText] = useState('');
  if (!nodes.length) return null;
  const shown = nodes.filter((n) => n.name.toLowerCase().includes(text.toLowerCase()));
  return (
    <>
      <h2 className="font-semibold">Most mentioned</h2>
      <input type="search" value={text} onChange={(e) => setText(e.target.value)} aria-label="Find a name" placeholder="Find a name" className="field mt-3 w-full" />
      <ul className="mt-3">
        {shown.map((n) => (
          <li key={n.ref} className="border-b border-line">
            <button type="button" onClick={() => choose(n.ref)} className="flex w-full items-baseline gap-3 py-1.5 text-left hover:bg-line/40">
              <span className="truncate">{n.name}</span>
              <span className="text-sm text-ink-3">{n.kind}</span>
              {n.conflicts > 0 && (
                <span className="text-sm">
                  <Mark tone="warn">{plural(n.conflicts, 'conflict')}</Mark>
                </span>
              )}
              <span className="num ml-auto">{count(n.memory_count)}</span>
            </button>
          </li>
        ))}
      </ul>
      {!shown.length && <p className="mt-3 text-ink-3">No name matches.</p>}
    </>
  );
}

function Dossier({ agent, entity, route }: { agent: string; entity: string; route: Route }) {
  const { data, error, reload } = useLoad(`${agent} ${entity}`, (s) => api.entity(agent, entity, s));
  if (error) return <Problem error={error} retry={reload} />;
  if (!data) return null;
  const { entity: e, relationship: with_, rules, relations, facts } = data;
  const open = (m: string) => route.set({ m });
  return (
    <>
      <div className="flex items-start justify-between gap-3">
        <h2 className="text-xl font-semibold">{e.name}</h2>
        <Button look="quiet" className="-mr-3" onClick={() => route.set({ n: null })}>
          All names
        </Button>
      </div>
      <p className="text-ink-2">
        {e.kind}
        {e.aliases?.length ? `, also ${e.aliases.join(', ')}` : ''}
      </p>
      {(with_?.core?.text || e.summary) && <p className="belief mt-3">{with_?.core?.text || e.summary}</p>}
      {with_?.stats?.last_at && (
        <p className="mt-2 text-sm text-ink-3">
          {plural(with_.stats.interactions ?? 0, 'interaction')}, last <Time at={with_.stats.last_at} />
        </p>
      )}
      <Section title="Rules" rows={rules}>
        {(r) => (
          <Row key={r.ref} onClick={() => open(r.ref)}>
            <span className="belief block">{r.text}</span>
            <span className="text-sm">
              <Mark tone={r.polarity === 'forbid' ? 'bad' : 'plain'}>{r.polarity === 'forbid' ? 'forbids' : 'requires'}</Mark>
            </span>
          </Row>
        )}
      </Section>
      <Section title="Connected to" rows={relations?.items} total={relations?.total}>
        {(r) => (
          <Row key={r.ref} onClick={() => route.set({ n: r.other.ref })}>
            {r.direction === 'in' ? (
              <>
                {r.other.name} <span className="text-ink-3">{words(r.predicate).toLowerCase()}</span> {e.name}
              </>
            ) : (
              <>
                <span className="text-ink-3">{words(r.predicate).toLowerCase()}</span> {r.other.name}
              </>
            )}
          </Row>
        )}
      </Section>
      <Section title="What is known" rows={facts?.items} total={facts?.total}>
        {(f) => (
          <Row key={f.ref} onClick={() => open(f.ref)}>
            <span className="belief block">{f.text}</span>
            {f.at && <span className="text-sm text-ink-3">since {date(f.at)}</span>}
          </Row>
        )}
      </Section>
      <Button className="mt-6" onClick={() => route.open('memories', { entity, name: e.name, status: 'all' })}>
        Every memory about {e.name}
      </Button>
    </>
  );
}

type Of<K extends 'facts' | 'relations'> = NonNullable<NonNullable<About[K]>['items']>[number];
function Section<T extends Of<'facts'> | Of<'relations'> | NonNullable<About['rules']>[number]>({ title, rows, total, children }: { title: string; rows?: T[]; total?: number; children: (row: T) => React.ReactNode }) {
  if (!rows?.length) return null;
  return (
    <section className="mt-7">
      <h3 className="mb-1 font-semibold">
        {title}
        {total !== undefined && total > rows.length && <span className="num ml-2 text-sm font-normal text-ink-3">{`${rows.length} of ${total}`}</span>}
      </h3>
      <ul>{rows.map(children)}</ul>
    </section>
  );
}

function Row({ onClick, children }: { onClick: () => void; children: React.ReactNode }) {
  return (
    <li className="border-b border-line">
      <button type="button" onClick={onClick} className={cx('block w-full py-2 text-left hover:bg-line/40')}>
        {children}
      </button>
    </li>
  );
}
