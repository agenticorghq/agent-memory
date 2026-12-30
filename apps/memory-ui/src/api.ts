// The inspector's answers, in the words of AMP-JSON (docs/agent-memory-interfaces.md).

export type Kind = 'fact' | 'event' | 'lesson' | 'preference' | 'observation' | 'rule';
export type Show = 'active' | 'superseded' | 'conflict' | 'retired' | 'all';
export type Verdict = 'helped' | 'misled' | 'irrelevant';

export interface Session {
  role: 'admin' | 'agent';
  agent_id: string | null;
  writes: boolean;
  server: string;
}

export interface Neighbour {
  ref: string;
  text: string;
  valid_from: string;
  valid_to: string | null;
  recorded_at: string;
  /** Only a part of the older of the two is over: both still hold. */
  partial: boolean;
}

export interface Thread {
  id: string;
  kind?: string;
  title?: string;
  link?: string;
  label?: string;
}

export interface EntityRef {
  ref: string;
  name: string;
  kind: string;
  role: string;
}

export interface Memory {
  id: string;
  ref: string;
  kind: Kind;
  trust: string;
  status: string;
  tier?: string;
  text: string;
  detail?: string;
  confidence: number;
  valid_from: string;
  valid_to?: string;
  recorded_at: string;
  retired_at?: string;
  retired_reason?: string;
  polarity?: string;
  triple?: { subject: string; predicate: string; object: string };
  tags?: string[];
  created_by?: string;
  score?: number;
  evidence?: { episode: string; seq: number }[];
  pinned: boolean;
  supersedes: Neighbour[];
  superseded_by: Neighbour[];
  contradicts: Neighbour[];
  session: Thread | null;
  entities: EntityRef[];
  utility: { helps: number; spread: number; ratings: number } | null;
  feedback: { verdict: string; any_question: boolean; at: string }[];
}

export interface Bank {
  agent_id: string;
  display_name: string;
  last_used_at?: string | null;
  counts: { active: number; rules: number; superseded: number; conflicts: number; retired: number; episodes: number };
}

export interface Latency {
  p50: number | null;
  p95: number | null;
  p99: number | null;
}

export interface Usage {
  recalls: number;
  degraded: number;
  degraded_reasons: Record<string, number>;
  answer_status: Record<string, number>;
  /** For an admin only. */
  abstain_reasons?: Record<string, number> | null;
  latency_ms: Latency;
  remembers: number;
  captures: number;
  contexts: number;
}

export interface Verb {
  verb: string;
  calls: number;
  errors?: number;
  p50_ms?: number;
  p95_ms?: number;
}

export interface Overview {
  server: string;
  now: string;
  since: string;
  agent: string | null;
  banks: Bank[];
  next_cursor: string | null;
  status: {
    embedder?: string;
    pending?: number;
    degraded?: string[];
    metrics?: {
      verbs?: Verb[];
      recall_quality?: Record<string, number>;
      curator?: Record<string, number | string>;
    };
  };
  usage: Usage | null;
  models: { embedder: string; verifier: string; curator: string };
  simd_lanes: number | null;
}

export interface MemoryPage {
  memories: Memory[];
  total: number;
  next_cursor: string | null;
}

export interface GraphNode {
  ref: string;
  name: string;
  kind: string;
  is_self: boolean;
  memory_count: number;
  conflicts: number;
  relationship_summary?: string | null;
}

export interface GraphEdge {
  from: string;
  to: string;
  type: 'relates_to' | 'mentions' | 'supersedes' | 'contradicts';
  label?: string | null;
  weight: number;
  memory?: string | null;
}

export interface GraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
  sampled_memories: number;
  total_memories: number;
}

export interface Rule {
  ref: string;
  polarity: string;
  text: string;
  key?: string;
  proposed?: boolean;
}

interface Items<T> {
  items?: T[];
  total?: number;
}

export interface Dossier {
  entity: { ref: string; name: string; kind: string; aliases?: string[]; is_self?: boolean; summary?: string };
  rules?: Rule[];
  facts?: Items<{ ref: string; text: string; at?: string; trust: string }>;
  relations?: Items<{ ref: string; predicate: string; direction: string; other: { ref: string; name: string } }>;
  relationship?: { core?: { text: string }; stats?: { mentions?: number; interactions?: number; first_at?: string; last_at?: string } };
}

export interface Episode {
  id: string;
  ref: string;
  session?: string;
  occurred_at: string;
  total_messages?: number;
  purged?: boolean;
  messages?: { seq: number; role: string; name?: string; author?: string; text: string; injected?: boolean }[];
}

export interface Trace {
  memory: Memory;
  episodes: Episode[] | null;
  sessions: Thread[] | null;
  chain: Memory[];
  conflicts: Memory[];
}

/** A memory as Recall delivers it: scored, and without the listing's neighbours. */
export type Found = Pick<Memory, 'id' | 'ref' | 'kind' | 'text' | 'trust' | 'valid_from' | 'valid_to' | 'recorded_at'> & {
  score: number | null;
  session: string | null;
  feedback: { verdict: string } | null;
};

export interface Recall {
  answer_status?: string;
  abstain_reason?: string | null;
  elapsed_ms: number;
  degraded: string[] | null;
  warnings: string[] | null;
  truncated: boolean | null;
  dropped: number | null;
  tokens: number | null;
  memories?: Found[];
  rules?: Rule[];
  conflicts?: { rule: string; rule_text: string; severity: string }[];
  evidence?: { episode: string; seq: number; text: string; at: string }[];
}

/** A refusal, in the server's words. */
export class Refusal extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

type Params = Record<string, string | number | null | undefined>;

export function withQuery(path: string, params: Params): string {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== null && v !== undefined && v !== '') q.set(k, String(v));
  const s = q.toString();
  return s ? `${path}?${s}` : path;
}

async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  let r: Response;
  try {
    r = await fetch(`/api/inspect/${path}`, { credentials: 'same-origin', ...init });
  } catch (e) {
    if (init.signal?.aborted) throw e;
    throw new Refusal(0, 'offline', 'The server does not answer. Check that agent-memoryd is running.');
  }
  if (r.status === 204) return undefined as T;
  const body = await r.json().catch(() => ({}));
  if (!r.ok) throw new Refusal(r.status, body.error ?? 'error', body.message ?? `The server answered ${r.status}.`);
  return body as T;
}

const post = (body: unknown, headers: Record<string, string> = {}): RequestInit => ({
  method: 'POST',
  headers: { 'Content-Type': 'application/json', ...headers },
  body: JSON.stringify(body),
});

const bank = (agent: string) => `agents/${encodeURIComponent(agent)}`;

export const api = {
  session: () => call<Session>('session'),
  loginWithCode: (code: string) => call<Session>('login', post({ code })),
  loginWithKey: (key: string) => call<Session>('login', post({}, { Authorization: `Bearer ${key}` })),
  logout: () => call<void>('logout', post({})),
  /** `numbersOnly` leaves the banks out: counting them opens every store. */
  overview: (since: string, agent: string | null, signal?: AbortSignal, numbersOnly = false) =>
    call<Overview>(withQuery('overview', { since, agent, banks: numbersOnly ? '0' : null }), { signal }),
  memories: (agent: string, q: Params, signal?: AbortSignal) =>
    call<MemoryPage>(withQuery(`${bank(agent)}/memories`, q), { signal }),
  graph: (agent: string, limit: number, signal?: AbortSignal) =>
    call<GraphData>(withQuery(`${bank(agent)}/graph`, { limit }), { signal }),
  entity: (agent: string, ref: string, signal?: AbortSignal) =>
    call<Dossier>(`${bank(agent)}/entities/${encodeURIComponent(ref)}`, { signal }),
  trace: (agent: string, ref: string, signal?: AbortSignal) =>
    call<Trace>(`${bank(agent)}/memories/${encodeURIComponent(ref)}/trace`, { signal }),
  recall: (agent: string, input: { query: string; as_of?: string; k?: number }) =>
    call<Recall>(`${bank(agent)}/recall`, post(input)),
  act: (agent: string, input: { action: 'pin' | 'unpin' | 'reflect' | 'forget'; ref: string; verdict?: Verdict; confirm?: string }) =>
    call<{ ok: true }>(`${bank(agent)}/actions`, post(input)),
};
