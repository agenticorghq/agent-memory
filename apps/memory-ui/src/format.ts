const DAY = 86_400_000;

const dayMonth = new Intl.DateTimeFormat('en', { day: 'numeric', month: 'short' });
const full = new Intl.DateTimeFormat('en', { day: 'numeric', month: 'short', year: 'numeric' });
const clock = new Intl.DateTimeFormat('en', { hour: '2-digit', minute: '2-digit', hour12: false });

export const ms = (t: string) => Date.parse(t);

/** "Mar 3, 2025"; a time of today is its clock time. */
export function date(t: string | number, now = Date.now()): string {
  const d = new Date(t);
  return Math.abs(now - d.getTime()) < DAY && d.toDateString() === new Date(now).toDateString()
    ? `today ${clock.format(d)}`
    : full.format(d);
}

export const exact = (t: string | number) => `${full.format(new Date(t))}, ${clock.format(new Date(t))}`;

export function ago(t: string | null | undefined, now = Date.now()): string {
  if (!t) return 'never';
  const s = Math.max(0, (now - ms(t)) / 1000);
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ago`;
  return s < 30 * 86_400 ? `${Math.floor(s / 86_400)} d ago` : full.format(new Date(t));
}

export const count = (n: number) => n.toLocaleString('en');

/** Milliseconds with as many digits as they deserve. */
export function millis(v: number | null | undefined): string {
  if (v === null || v === undefined) return '–';
  return v < 10 ? v.toFixed(2) : v < 100 ? v.toFixed(1) : Math.round(v).toLocaleString('en');
}

export const share = (part: number, whole: number) => (whole ? `${((100 * part) / whole).toFixed(part && part < whole ? 1 : 0)}%` : '–');

/** A server word as people read it: `vector_late` is "vector late". */
export const words = (w: string) => REASONS[w] ?? w.replaceAll('_', ' ');

/** Why Recall abstained or ran without a part, as a person would say it. */
const REASONS: Record<string, string> = {
  empty_query: 'nothing was asked',
  no_candidates: 'nothing matched',
  entity_scoped_empty: 'nothing about that name',
  label_lexical_miss: 'the words are not remembered',
  verifier_abstain: 'matches do not answer it',
  privacy_filtered: 'about a forgotten person',
  not_delivered: 'no room for it',
  vector_unavailable: 'no search by meaning',
  vector_late: 'search by meaning was late',
  vector_loading: 'search by meaning still loading',
  verifier_unavailable: 'no answer check',
  verifier_late: 'answer check was late',
};

export const plural = (n: number, one: string, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;

export interface Tick {
  at: number;
  label: string;
}

/** Round calendar marks across a span: years, months, days or hours, at most about eight. */
export function ticks(from: number, to: number): Tick[] {
  const span = to - from;
  const out: Tick[] = [];
  const d = new Date(from);
  if (span > 120 * DAY) {
    const months = [3, 6, 12, 24, 60].find((m) => span / (m * 30.4 * DAY) <= 8) ?? 120;
    const start = new Date(d.getFullYear(), 0, 1);
    for (let i = 0; ; i += months) {
      const t = new Date(start.getFullYear(), i, 1);
      if (t.getTime() > to) break;
      const label = t.getMonth() ? new Intl.DateTimeFormat('en', { month: 'short' }).format(t) : String(t.getFullYear());
      if (t.getTime() >= from) out.push({ at: t.getTime(), label });
    }
    return out;
  }
  const step = [1 / 24 / 12, 1 / 24, 1 / 4, 1, 7, 14, 30].find((s) => span / (s * DAY) <= 8) ?? 30;
  const start = step >= 1 ? new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime() : Math.floor(from / (step * DAY)) * step * DAY;
  for (let t = start; t <= to; t += step * DAY) {
    if (t >= from) out.push({ at: t, label: step >= 1 ? dayMonth.format(t) : clock.format(t) });
  }
  return out;
}

export interface Piece {
  text: string;
  change: 'same' | 'gone' | 'new';
}

/** What changed between two versions, word by word (longest common subsequence). */
export function diff(before: string, after: string): Piece[] {
  const a = before.split(/(?<=\s)/);
  const b = after.split(/(?<=\s)/);
  const same = (i: number, j: number) => a[i].trim() === b[j].trim();
  const len = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--) len[i][j] = same(i, j) ? len[i + 1][j + 1] + 1 : Math.max(len[i + 1][j], len[i][j + 1]);
  const out: Piece[] = [];
  const push = (text: string, change: Piece['change']) => {
    const last = out.at(-1);
    if (last?.change === change) last.text += text;
    else out.push({ text, change });
  };
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && same(i, j)) {
      push(b[j++], 'same');
      i++;
    } else if (j >= b.length || (i < a.length && len[i + 1][j] >= len[i][j + 1])) push(a[i++], 'gone');
    else push(b[j++], 'new');
  }
  return out;
}
