// ⌘K: ask, find or go anywhere.
import { type KeyboardEvent, useEffect, useRef, useState } from 'react';
import { NAMES } from './App';
import { api, type Bank, type Memory } from './api';
import { type Route, VIEWS } from './route';
import { cx, useSettled } from './ui';

interface Item {
  id: string;
  name: string;
  hint: string;
  belief?: boolean;
  run: () => void;
}

interface Props {
  route: Route;
  agent: string;
  banks: Bank[];
  flipTheme: () => void;
  close: () => void;
}

export function Palette({ route, agent, banks, flipTheme, close }: Props) {
  const box = useRef<HTMLDialogElement>(null);
  const [text, setText] = useState('');
  const [found, setFound] = useState<Memory[]>([]);
  const [at, setAt] = useState(0);
  useEffect(() => box.current?.showModal(), []);
  useSettled(text.trim(), 120, (q) => {
    if (!q || !agent) return setFound([]);
    api.memories(agent, { q, limit: 5 }).then(
      (p) => setFound(p.memories),
      () => setFound([]),
    );
  });

  const q = text.trim();
  const has = (s: string) => s.toLowerCase().includes(q.toLowerCase());
  const items: Item[] = [];
  if (q)
    items.push(
      { id: 'ask', name: `Ask “${q}”`, hint: 'Recall lab', run: () => route.open('recall', { q, run: '1' }) },
      { id: 'filter', name: `Memories with “${q}”`, hint: 'Memories', run: () => route.open('memories', { q }) },
      ...found.map((m) => ({ id: m.id, name: m.text, hint: m.kind, belief: true, run: () => route.set({ m: m.ref }) })),
    );
  for (const v of VIEWS) if (has(NAMES[v])) items.push({ id: v, name: NAMES[v], hint: 'Go to', run: () => route.open(v) });
  for (const b of banks)
    if (b.agent_id !== agent && has(b.display_name || b.agent_id))
      items.push({ id: b.agent_id, name: b.display_name || b.agent_id, hint: 'Switch bank', run: () => route.open(route.view, { agent: b.agent_id }) });
  if (has('Switch theme light dark')) items.push({ id: 'theme', name: 'Switch between light and dark', hint: 'Theme', run: flipTheme });

  const chosen = Math.min(at, items.length - 1);
  const pick = (i: Item | undefined) => {
    if (!i) return;
    close();
    i.run();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Enter') pick(items[chosen]);
    else if (e.key === 'ArrowDown') setAt((chosen + 1) % items.length);
    else if (e.key === 'ArrowUp') setAt((chosen - 1 + items.length) % items.length);
    else return;
    e.preventDefault();
  };
  return (
    <dialog
      ref={box}
      onClose={close}
      onClick={(e) => e.target === box.current && close()}
      aria-label="Search or ask"
      className="mx-auto mt-[14vh] w-full max-w-xl overflow-hidden rounded-lg border border-line-strong bg-panel p-0 text-ink shadow-[0_24px_60px_rgb(var(--shade)/0.25)]"
    >
      <input
        autoFocus
        role="combobox"
        aria-expanded
        aria-controls="palette"
        aria-activedescendant={items[chosen] && `palette-${items[chosen].id}`}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setAt(0);
        }}
        onKeyDown={onKey}
        placeholder="Ask a question, find a memory, or go to a view"
        className="h-13 w-full border-b border-line bg-transparent px-5 text-lg outline-none"
      />
      <ul id="palette" role="listbox" className="max-h-[50vh] overflow-y-auto p-2">
        {items.map((i, n) => (
          <li
            key={i.id}
            id={`palette-${i.id}`}
            role="option"
            aria-selected={n === chosen}
            onMouseMove={() => setAt(n)}
            onClick={() => pick(i)}
            className={cx('flex cursor-pointer items-baseline justify-between gap-4 rounded-md px-3 py-1.5', n === chosen && 'bg-line')}
          >
            <span className={cx('truncate', i.belief && 'font-serif')}>{i.name}</span>
            <span className="shrink-0 text-sm text-ink-3">{i.hint}</span>
          </li>
        ))}
      </ul>
    </dialog>
  );
}
