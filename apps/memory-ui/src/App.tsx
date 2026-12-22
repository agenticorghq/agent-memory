import { useCallback, useEffect, useState } from 'react';
import { api, type Bank, Refusal, type Session } from './api';
import { Palette } from './Palette';
import { type Route, useRoute, type View, VIEWS } from './route';
import { Trace } from './Trace';
import { Key, Problem, cx, useLoad } from './ui';
import { Graph } from './views/Graph';
import { Login } from './views/Login';
import { Memories } from './views/Memories';
import { Overview } from './views/Overview';
import { RecallLab } from './views/RecallLab';

export const NAMES: Record<View, string> = { overview: 'Overview', memories: 'Memories', graph: 'Graph', recall: 'Recall lab' };

/** What every view is given. */
export interface ViewProps {
  route: Route;
  agent: string;
  session: Session;
  /** Changes whenever an action changed the bank, so that views load again. */
  version: number;
}

function useTheme() {
  const [theme, setTheme] = useState(() => {
    const kept = localStorage.getItem('theme');
    return kept === 'dark' || kept === 'light' ? kept : matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  });
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
  const flip = useCallback(
    () =>
      setTheme((t) => {
        const next = t === 'dark' ? 'light' : 'dark';
        localStorage.setItem('theme', next);
        return next;
      }),
    [],
  );
  return [theme, flip] as const;
}

export function App() {
  const [session, setSession] = useState<Session | null>();
  const [problem, setProblem] = useState<unknown>();
  const [theme, flipTheme] = useTheme();

  const enter = useCallback(async () => {
    setProblem(undefined);
    const code = location.hash.match(/^#login=(.+)$/)?.[1];
    if (code) history.replaceState(null, '', location.pathname + location.search);
    try {
      setSession(code ? await api.loginWithCode(code) : await api.session());
    } catch (e) {
      if (code || !(e instanceof Refusal && e.status === 401)) setProblem(e);
      setSession(null);
    }
  }, []);
  useEffect(() => {
    void enter();
    const out = () => setSession(null);
    window.addEventListener('logged-out', out);
    window.addEventListener('hashchange', enter);
    return () => {
      window.removeEventListener('logged-out', out);
      window.removeEventListener('hashchange', enter);
    };
  }, [enter]);

  if (session === undefined) return null;
  if (session === null) return <Login problem={problem} onLogin={setSession} />;
  return <Explorer session={session} onSession={setSession} theme={theme} flipTheme={flipTheme} />;
}

interface ExplorerProps {
  session: Session;
  onSession: (s: Session | null) => void;
  theme: string;
  flipTheme: () => void;
}

function Explorer({ session, onSession, theme, flipTheme }: ExplorerProps) {
  const route = useRoute();
  const [palette, setPalette] = useState(false);
  const [version, setVersion] = useState(0);
  const banks = useLoad(`banks ${version}`, (s) => api.overview('1h', null, s).then((o) => o.banks));
  const agent = route.get('agent') || session.agent_id || banks.data?.[0]?.agent_id || '';
  const opened = route.get('m');

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPalette((p) => !p);
        return;
      }
      const typing = (e.target as HTMLElement).closest?.('input, textarea, select, dialog');
      if (typing || e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === 'Escape' && opened) route.set({ m: null });
      const view = VIEWS[Number(e.key) - 1];
      if (view) route.open(view);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [route, opened]);

  useEffect(() => {
    document.title = `${NAMES[route.view]}, Memory Explorer`;
  }, [route.view]);

  const changed = useCallback(() => {
    setVersion((v) => v + 1);
    api.session().then(onSession, () => {});
  }, [onSession]);
  const logout = () => api.logout().finally(() => onSession(null));

  const props: ViewProps = { route, agent, session, version };
  return (
    <div className="flex h-full max-md:flex-col">
      <Sidebar {...{ route, agent, banks: banks.data ?? [], session, theme, flipTheme, logout }} openPalette={() => setPalette(true)} />
      <main className="relative min-w-0 flex-1 overflow-hidden border-line bg-panel md:border-l">
        {!agent && !banks.data && banks.error ? (
          <div className="p-8">
            <Problem error={banks.error} retry={banks.reload} />
          </div>
        ) : (
          <>
            {route.view === 'overview' && <Overview {...props} />}
            {route.view === 'memories' && agent && <Memories key={agent} {...props} />}
            {route.view === 'graph' && agent && <Graph key={agent} {...props} />}
            {route.view === 'recall' && agent && <RecallLab key={agent} {...props} />}
          </>
        )}
        {opened && agent && <Trace key={`${agent} ${opened}`} agent={agent} memory={opened} {...{ route, session, changed }} />}
      </main>
      {palette && <Palette {...{ route, agent, banks: banks.data ?? [], flipTheme }} close={() => setPalette(false)} />}
    </div>
  );
}

interface SidebarProps {
  route: Route;
  agent: string;
  banks: Bank[];
  session: Session;
  theme: string;
  flipTheme: () => void;
  logout: () => void;
  openPalette: () => void;
}

function Sidebar({ route, agent, banks, session, theme, flipTheme, logout, openPalette }: SidebarProps) {
  return (
    <aside className="flex shrink-0 flex-col gap-5 px-3 py-4 max-md:flex-row max-md:flex-wrap max-md:items-center max-md:gap-3 md:w-60">
      <div className="flex items-center gap-2 px-2 font-semibold">
        <svg viewBox="0 0 16 16" className="size-4 fill-current" aria-hidden>
          <rect x="1" y="3" width="7" height="2.5" rx="1" />
          <rect x="5" y="6.75" width="8" height="2.5" rx="1" />
          <rect x="9" y="10.5" width="6" height="2.5" rx="1" />
        </svg>
        Memory Explorer
      </div>
      <label className="px-2">
        <span className="mb-1 block text-sm text-ink-3 max-md:sr-only">Memory bank</span>
        <select
          className="field w-full"
          value={agent}
          onChange={(e) => route.open(route.view, { agent: e.target.value })}
          disabled={banks.length < 2}
        >
          {banks.map((b) => (
            <option key={b.agent_id} value={b.agent_id}>
              {b.display_name || b.agent_id}
            </option>
          ))}
        </select>
      </label>
      <nav className="flex flex-col gap-0.5 max-md:flex-row">
        {VIEWS.map((v, i) => (
          <a
            key={v}
            href={`/${v}?agent=${encodeURIComponent(agent)}`}
            aria-current={route.view === v ? 'page' : undefined}
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey) return;
              e.preventDefault();
              route.open(v);
            }}
            className={cx(
              'group flex h-8 items-center justify-between rounded-md px-2',
              route.view === v ? 'bg-line font-medium' : 'text-ink-2 hover:bg-line/60 hover:text-ink',
            )}
          >
            {NAMES[v]}
            <span className="num text-xs text-ink-3 opacity-0 group-hover:opacity-100 max-md:hidden">{i + 1}</span>
          </a>
        ))}
      </nav>
      <button
        type="button"
        onClick={openPalette}
        className="flex h-8 items-center justify-between rounded-md px-2 text-ink-2 hover:bg-line/60 hover:text-ink"
      >
        Search or ask
        <span className="max-md:hidden">
          <Key>⌘K</Key>
        </span>
      </button>
      <div className="mt-auto flex flex-col gap-0.5 text-sm text-ink-2 max-md:mt-0 max-md:ml-auto max-md:flex-row">
        <span className="px-2 pb-1 text-ink-3 max-md:hidden">
          {session.role === 'admin' ? 'Admin' : 'One bank'}
          {session.writes ? '' : ', reading only'}
        </span>
        <button type="button" onClick={flipTheme} className="h-7 rounded-md px-2 text-left hover:bg-line/60 hover:text-ink">
          {theme === 'dark' ? 'Light theme' : 'Dark theme'}
        </button>
        <button type="button" onClick={logout} className="h-7 rounded-md px-2 text-left hover:bg-line/60 hover:text-ink">
          Log out
        </button>
      </div>
    </aside>
  );
}
