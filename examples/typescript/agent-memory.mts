// agent-memory from TypeScript: remember, recall and capture over the command line.
//
// Copy this file into your program. It needs Node 22.18+, `agent-memory` on PATH,
// a running server, and must run inside the folder where you ran `agent-memory init <handle>`.
// For `tsc`, turn on `allowImportingTsExtensions` or `rewriteRelativeImportExtensions`.

import { execFile } from "node:child_process";
import { realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The call did not succeed. `code` is e.g. "unavailable" or "invalid_input". */
export class MemoryFailed extends Error {
  code: string;
  constructor(code: string, message: string, hint?: string) {
    super(`${code}: ${message}` + (hint ? ` (${hint})` : ""));
    this.code = code;
  }
}

export type Memory = { ref: string; text: string };
export type Recalled = { memories: Memory[]; answer_status: string | null };
export type Message = { role: "user" | "assistant" | "tool" | "system"; text: string };
type Options = { session?: string; key?: string };

function call(verb: string, fields: object, agent: string, options: Options = {}): Promise<any> {
  const args = [verb, "--agent", agent, "--format", "json", "--input-json", "-"];
  if (options.session) args.push("--session", options.session);
  if (options.key) args.push("--idempotency-key", options.key);
  return new Promise((resolve, reject) => {
    const limits = { timeout: 30_000, maxBuffer: 16 * 1024 * 1024 };
    const child = execFile("agent-memory", args, limits, (error, stdout, stderr) => {
      let reply;
      try {
        reply = JSON.parse(stdout);
      } catch {
        // Handled below with every other reply that is not the command line's own.
      }
      if (reply?.ok === true) resolve(reply.data);
      else if (reply?.error?.code) {
        reject(new MemoryFailed(reply.error.code, reply.error.message, reply.error.hint));
      } else reject(new MemoryFailed("no_reply", stderr.trim() || String(error ?? "unknown reply")));
    });
    // The input goes over standard input, so no text is ever read as a flag.
    // A CLI that could not start or exits early is reported by the callback above.
    child.stdin?.on("error", () => {});
    child.stdin?.end(JSON.stringify(fields));
  });
}

/** Saves one memory (at least 8 bytes of text) and returns its reference. */
export async function remember(text: string, agent: string, key?: string): Promise<string> {
  return (await call("remember", { text }, agent, { key })).written[0].ref;
}

/** Returns the memories that fit the question, and whether they answer it. */
export function recall(question: string, agent: string): Promise<Recalled> {
  return call("recall", { query: question }, agent);
}

/** Hands over a conversation and returns its id. */
export async function capture(messages: Message[], agent: string, options?: Options): Promise<string> {
  const events = [{ episode: { messages } }];
  return (await call("capture", { events }, agent, options)).accepted[0].episode;
}

// True when this file is the program being run, not imported.
function isMain(): boolean {
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false; // No first argument, or one that is not a file.
  }
}

if (isMain()) {
  const handle = process.argv[2] ?? "copilot";
  console.log("saved", await remember("Run formatting before the unit tests.", handle));
  for (const memory of (await recall("What runs before the tests?", handle)).memories) {
    console.log("recalled", memory.ref, memory.text);
  }
  const talk: Message[] = [
    { role: "user", text: "Which check comes first?" },
    { role: "assistant", text: "Formatting." },
  ];
  console.log("captured", await capture(talk, handle));
}
