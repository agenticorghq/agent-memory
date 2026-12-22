import { type FormEvent, useState } from 'react';
import { api, type Session } from '../api';
import { Button, Problem } from '../ui';

export function Login({ problem, onLogin }: { problem: unknown; onLogin: (s: Session) => void }) {
  const [key, setKey] = useState('');
  const [error, setError] = useState<unknown>(problem);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    api.loginWithKey(key.trim()).then(onLogin, setError);
  };
  return (
    <main className="mx-auto flex h-full max-w-lg flex-col justify-center gap-8 px-6">
      <div>
        <h1 className="text-2xl font-semibold">Memory Explorer</h1>
        <p className="mt-2 text-lg text-ink-2">See what an agent remembers, where it learned it, and what it would answer.</p>
      </div>
      {error ? <Problem error={error} /> : null}
      <section>
        <h2 className="font-medium">See every bank</h2>
        <p className="mt-1 text-ink-2">Run this where the server runs, then open the address it prints. It works once, for a minute.</p>
        <code className="num mt-3 block rounded-md border border-line-strong bg-raised px-3 py-2 select-all">agent-memoryd ui login</code>
      </section>
      <form onSubmit={submit}>
        <label className="block">
          <span className="font-medium">See one agent’s bank</span>
          <span className="mt-1 block text-ink-2">Paste that agent’s key. The page trades it for a session and does not keep it.</span>
          <input
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder="amk_…"
            className="field num mt-3 h-9 w-full"
          />
        </label>
        <Button type="submit" look="primary" className="mt-3" disabled={!key.trim()}>
          Log in
        </Button>
      </form>
    </main>
  );
}
