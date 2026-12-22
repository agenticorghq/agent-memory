// The address holds everything a view shows, so a link reopens it and Back undoes it.
import { useMemo, useSyncExternalStore } from 'react';

export const VIEWS = ['overview', 'memories', 'graph', 'recall'] as const;
export type View = (typeof VIEWS)[number];

const listeners = new Set<() => void>();
const announce = () => listeners.forEach((l) => l());
window.addEventListener('popstate', announce);

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

function go(url: string, replace: boolean) {
  history[replace ? 'replaceState' : 'pushState'](null, '', url);
  announce();
}

type Change = Record<string, string | null>;

function address(view: string, params: URLSearchParams): string {
  const s = params.toString();
  return `/${view}${s ? `?${s}` : ''}`;
}

export function useRoute() {
  const href = useSyncExternalStore(subscribe, () => location.pathname + location.search);
  return useMemo(() => {
    const url = new URL(href, location.origin);
    const word = url.pathname.slice(1);
    const view: View = VIEWS.find((v) => v === word) ?? 'overview';
    const change = (c: Change) => {
      const p = new URLSearchParams(url.search);
      for (const [k, v] of Object.entries(c)) v ? p.set(k, v) : p.delete(k);
      return p;
    };
    return {
      view,
      get: (k: string) => url.searchParams.get(k) ?? '',
      /** Changes the view's own state; typing and dragging replace, choices push. */
      set: (c: Change, replace = false) => go(address(view, change(c)), replace),
      /** Opens another view. The bank stays; the rest of the old view's state goes. */
      open: (to: View, c: Change = {}) => {
        const kept = new URLSearchParams();
        const agent = url.searchParams.get('agent');
        if (agent) kept.set('agent', agent);
        for (const [k, v] of Object.entries(c)) v ? kept.set(k, v) : kept.delete(k);
        go(address(to, kept), false);
      },
    };
  }, [href]);
}

export type Route = ReturnType<typeof useRoute>;
