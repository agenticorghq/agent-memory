// The time a belief held, drawn on one shared axis. Dragging the axis asks what was believed then.
import { type KeyboardEvent, type PointerEvent, useMemo, useRef, useState } from 'react';
import type { Memory } from './api';
import { date, exact, ms, ticks } from './format';
import { cx, fill, standing } from './ui';

export interface Span {
  from: number;
  to: number;
  now: number;
}

/** The axis that fits these memories and today. */
export function spanOf(rows: Memory[], now: number): Span {
  const starts = rows.flatMap((m) => [m, ...m.supersedes]).map((m) => ms(m.valid_from));
  const ends = rows.map((m) => (m.valid_to ? ms(m.valid_to) : now));
  const from = Math.min(now - 3_600_000, ...starts);
  const to = Math.max(now, ...ends);
  return { from: from - (to - from) * 0.03, to: to + (to - from) * 0.02, now };
}

const place = (s: Span, t: number) => `${(100 * (Math.min(Math.max(t, s.from), s.to) - s.from)) / (s.to - s.from)}%`;
const between = (s: Span, a: number, b: number) => `max(3px, ${(100 * (Math.min(b, s.to) - Math.max(a, s.from))) / (s.to - s.from)}%)`;

export function Life({ of: m, span }: { of: Memory; span: Span }) {
  const from = ms(m.valid_from);
  const end = m.valid_to ? ms(m.valid_to) : m.retired_at ? ms(m.retired_at) : null;
  const tone = standing(m, span.now).tone;
  const title = `True from ${exact(from)}${end ? ` until ${exact(end)}` : ''}. Learned ${exact(m.recorded_at)}.`;
  return (
    <div className="relative h-full" title={title}>
      {m.supersedes.filter((n) => !n.partial).map((old) => (
        <span
          key={old.ref}
          className={cx('absolute top-1/2 h-1.5 -translate-y-1/2 rounded-l-sm opacity-60', fill('warn'))}
          style={{ left: place(span, ms(old.valid_from)), width: between(span, ms(old.valid_from), old.valid_to ? ms(old.valid_to) : from) }}
        />
      ))}
      <span
        className={cx('absolute top-1/2 h-1.5 -translate-y-1/2 rounded-l-sm', fill(tone), end !== null && 'rounded-r-sm')}
        style={{ left: place(span, from), width: between(span, from, end ?? span.now), boxShadow: '-2px 0 0 var(--panel)' }}
      />
    </div>
  );
}

interface AxisProps {
  span: Span;
  at: number | null;
  onChange: (at: number | null) => void;
}

/** The calendar above the rows, and the handle that travels in time. */
export function Axis({ span, at, onChange }: AxisProps) {
  const track = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<number | null>(null);
  const marks = useMemo(() => ticks(span.from, span.to), [span]);
  const shown = drag ?? at ?? span.now;
  const step = (span.to - span.from) / 100;

  const snap = (t: number) => {
    if (t >= span.now - step / 2) return null;
    if (span.to - span.from < 30 * 86_400_000) return Math.round(t);
    const d = new Date(t);
    return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  };
  const timeAt = (e: PointerEvent) => {
    const box = track.current!.getBoundingClientRect();
    const part = Math.min(1, Math.max(0, (e.clientX - box.left) / box.width));
    return Math.min(span.now, span.from + part * (span.to - span.from));
  };
  const keys = (e: KeyboardEvent) => {
    const by = { ArrowLeft: -step, ArrowRight: step, PageDown: -10 * step, PageUp: 10 * step }[e.key];
    if (by) onChange(snap(Math.max(span.from, shown + by)));
    else if (e.key === 'End') onChange(null);
    else if (e.key === 'Home') onChange(snap(span.from));
    else return;
    e.preventDefault();
  };
  return (
    <div
      ref={track}
      className="relative h-11 cursor-ew-resize touch-none select-none"
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        setDrag(timeAt(e));
      }}
      onPointerMove={(e) => drag !== null && setDrag(timeAt(e))}
      onPointerUp={() => {
        if (drag !== null) onChange(snap(drag));
        setDrag(null);
      }}
      onPointerCancel={() => setDrag(null)}
    >
      {marks.filter((t) => t.at < span.to - 6 * step).map((t) => (
        <span key={t.at} className="num absolute bottom-0 h-3 border-l border-line-strong pl-1 text-xs leading-3 text-ink-3" style={{ left: place(span, t.at) }}>
          {t.label}
        </span>
      ))}
      <span
        role="slider"
        tabIndex={0}
        aria-label="Show what was believed at"
        aria-valuemin={span.from}
        aria-valuemax={span.now}
        aria-valuenow={shown}
        aria-valuetext={at === null && drag === null ? 'now' : exact(shown)}
        onKeyDown={keys}
        className="absolute top-0 z-20 h-5 -translate-x-1/2 rounded bg-ink px-1.5 text-xs leading-5 whitespace-nowrap text-panel"
        style={{ left: `clamp(1.5rem, ${place(span, shown)}, calc(100% - 1.5rem))` }}
      >
        {at === null && drag === null ? 'now' : date(shown)}
      </span>
      <Needle span={span} at={shown} className="top-5 bottom-0" />
    </div>
  );
}

export function Needle({ span, at, className }: { span: Span; at: number; className?: string }) {
  return <span aria-hidden className={cx('pointer-events-none absolute w-px bg-ink/70', className)} style={{ left: place(span, at) }} />;
}
