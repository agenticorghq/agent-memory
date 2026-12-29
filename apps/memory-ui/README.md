# Memory Explorer

A page for people over the inspector API of `agent-memoryd` ([deployment guide](../../docs/deployment-guide.md#memory-explorer-inspect_http)): what an agent remembers and when it was true, where it learned it, how names connect, and what Recall would answer.

```sh
npm ci
npm run typecheck
npm run build        # writes dist/, which loads nothing from elsewhere
agent-memoryd serve --inspect-http-listen 127.0.0.1:8444 --inspect-http-no-tls --inspect-http-static apps/memory-ui/dist
agent-memoryd ui login
```

`npm run dev` serves the page with live reload against a server on `127.0.0.1:8444`; open `#login=<code>` on its address.

| Path | What it is |
| --- | --- |
| `src/api.ts` | The endpoints and their types |
| `src/route.ts` | The address as the state of a view |
| `src/Timeline.tsx` | The shared time axis and each belief's bar |
| `src/Trace.tsx` | The panel of one memory, with its actions |
| `src/views/` | Overview, Memories, Graph, Recall lab, Login |
| `demo/seed.mjs` | Fills a throwaway server with two invented agents |
| `demo/curator.mjs` | A scripted stand-in for the background model, so the demo learns the same facts every time (`[curator] mode = "command"`) |
| `demo/check.mjs` | Walks every view in headless Chromium and keeps pictures |

Keys: `1` to `4` switch views, `⌘K` asks or finds, `j` and `k` walk the list, `Esc` closes.

Colour only carries meaning: green is grounded or current, amber is replaced or contested, red is an error or a forbidding rule, slate is historical or held back. The state is always written beside it.

Bundled web fonts (`Schibsted Grotesk`, `Source Serif 4`, `Spline Sans Mono`) are licensed under the SIL Open Font License 1.1; see [NOTICE](NOTICE).
