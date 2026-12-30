import { type ButtonHTMLAttributes, type ReactNode, useCallback, useEffect, useRef, useState } from 'react';
import type { Memory, Neighbour, Thread } from './api';
import { Refusal } from './api';
import { date, diff, exact } from './format';

export const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(' ');

export type Tone = 'ok' | 'warn' | 'bad' | 'past' | 'plain';
const TEXT: Record<Tone, string> = { ok: 'text-ok', warn: 'text-warn', bad: 'text-bad', past: 'text-past', plain: 'text-ink-2' };
const FILL: Record<Tone, string> = { ok: 'bg-ok', warn: 'bg-warn', bad: 'bg-bad', past: 'bg-past', plain: 'bg-ink-3' };
export const fill = (t: Tone) => FILL[t];

/** A state in words with its colour beside it, never colour alone. */
export function Mark({ tone, children }: { tone: Tone; children: ReactNode }) {
  return (
    <span className={cx('inline-flex items-center gap-1.5 whitespace-nowrap', TEXT[tone])}>
      <span aria-hidden className={cx('size-1.5 rounded-full', FILL[tone])} />
      {children}
    </span>
  );
}

type Look = 'primary' | 'quiet' | 'line' | 'danger';
const LOOK: Record<Look, string> = {
  primary: 'bg-ink text-panel hover:opacity-85',
  line: 'border border-line-strong bg-raised hover:border-ink-3',
  quiet: 'text-ink-2 hover:bg-line/60 hover:text-ink',
  danger: 'bg-bad text-panel hover:opacity-85',
};

export function Button({ look = 'line', className, ...p }: { look?: Look } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      {...p}
      className={cx(
        'inline-flex h-8 items-center gap-2 rounded-md px-3 font-medium whitespace-nowrap transition-colors disabled:opacity-45',
        LOOK[look],
        className,
      )}
    />
  );
}

/** One choice of a few, all in view. */
export function Choice<T extends string>({ label, options, value, onChange }: { label: string; options: [T, string][]; value: T; onChange: (v: T) => void }) {
  return (
    <div role="radiogroup" aria-label={label} className="flex rounded-md border border-line-strong bg-raised p-0.5">
      {options.map(([v, name]) => (
        <button
          key={v}
          type="button"
          role="radio"
          aria-checked={v === value}
          onClick={() => onChange(v)}
          className={cx('h-6.5 rounded px-2.5 whitespace-nowrap', v === value ? 'bg-ink text-panel' : 'text-ink-2 hover:text-ink')}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

export function Key({ children }: { children: ReactNode }) {
  return <kbd className="num rounded border border-line-strong px-1 text-xs text-ink-3">{children}</kbd>;
}

export function Time({ at }: { at: string }) {
  return (
    <time dateTime={at} title={exact(at)}>
      {date(at)}
    </time>
  );
}

export function Problem({ error, retry }: { error: unknown; retry?: () => void }) {
  return (
    <div role="alert" className="flex items-center gap-3 border-l-2 border-bad py-1 pl-3">
      <span>{error instanceof Error ? error.message : String(error)}</span>
      {retry && (
        <Button look="quiet" onClick={retry}>
          Try again
        </Button>
      )}
    </div>
  );
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="max-w-md py-14">
      <p className="text-lg font-medium">{title}</p>
      {children && <p className="mt-1.5 text-ink-2">{children}</p>}
    </div>
  );
}

/** "learned in Port move", the conversation a memory came from. */
export function ThreadName({ of }: { of: Thread }) {
  const name = of.title || of.label || of.id;
  const kind = of.kind || 'session';
  return (
    <span>
      from {kind}{' '}
      {of.link ? (
        <a href={of.link} target="_blank" rel="noreferrer" className="text-ink underline decoration-line-strong underline-offset-2">
          “{name}”
        </a>
      ) : (
        <span className="text-ink">“{name}”</span>
      )}
    </span>
  );
}

/** Two versions of one belief in one line. */
export function Diff({ before, after }: { before: string; after: string }) {
  const pieces = diff(before, after);
  const kept = pieces.filter((p) => p.change === 'same').reduce((n, p) => n + p.text.length, 0);
  // Versions that share little read better one under the other.
  if (kept < after.length * 0.35)
    return (
      <span className="block">
        <del className="block text-ink-3 decoration-warn">{before}</del>
        <ins className="block no-underline">{after}</ins>
      </span>
    );
  return (
    <span>
      {pieces.map((p, i) =>
        p.change === 'same' ? (
          <span key={i}>{p.text}</span>
        ) : p.change === 'gone' ? (
          <del key={i} className="mr-1 text-ink-3 decoration-warn">
            {p.text.trimEnd()}
          </del>
        ) : (
          <ins key={i} className="bg-ok/12 no-underline">
            {p.text}
          </ins>
        ),
      )}
    </span>
  );
}

/** What a memory contradicts at `at`: a rival that has ended is settled. */
export const rivals = <T extends { valid_to?: string | null }>(of: T[], at = Date.now()) => of.filter((r) => !r.valid_to || Date.parse(r.valid_to) > at);

/** What a memory is worth today, in a word. */
export function standing(m: Memory, now = Date.now()): { tone: Tone; word: string } {
  if (m.status !== 'active') return { tone: 'past', word: m.status };
  if (m.superseded_by.some((n) => !n.partial)) return { tone: 'warn', word: 'replaced' };
  if (m.valid_to && Date.parse(m.valid_to) <= now) return { tone: 'past', word: 'ended' };
  if (rivals(m.contradicts, now).length) return { tone: 'warn', word: 'contested' };
  if (m.kind === 'rule' && m.polarity === 'forbid') return { tone: 'bad', word: 'forbids' };
  return { tone: 'ok', word: 'current' };
}

export type { Neighbour };

/** Loads on mount and whenever `key` changes; keeps the last answer on screen meanwhile. */
export function useLoad<T>(key: string, load: (signal: AbortSignal) => Promise<T>) {
  const [state, setState] = useState<{ data?: T; error?: unknown; key?: string }>({});
  const [turn, setTurn] = useState(0);
  const latest = useRef(load);
  latest.current = load;
  useEffect(() => {
    const stop = new AbortController();
    latest.current(stop.signal).then(
      (data) => stop.signal.aborted || setState({ data, key }),
      (error) => {
        if (stop.signal.aborted) return;
        if (error instanceof Refusal && error.status === 401) window.dispatchEvent(new Event('logged-out'));
        setState((s) => ({ ...s, error, key }));
      },
    );
    return () => stop.abort();
  }, [key, turn]);
  const reload = useCallback(() => setTurn((t) => t + 1), []);
  return { data: state.data, error: state.error, stale: state.key !== key, reload };
}

/** Runs `f` after the value has rested. */
export function useSettled<T>(value: T, delay: number, f: (v: T) => void) {
  const run = useRef(f);
  run.current = f;
  const first = useRef(true);
  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    const t = setTimeout(() => run.current(value), delay);
    return () => clearTimeout(t);
  }, [value, delay]);
}
