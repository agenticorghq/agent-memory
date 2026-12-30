// Checks the TypeScript example against a running server, or with `down` against a stopped one.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { capture, MemoryFailed, recall, remember, type Message } from "./typescript/agent-memory.mts";

const AGENT = "copilot";
const TEXTS = [
  'Bo wrote "merge it" and it\'s merged; $PATH `ls` \\ stays text.',
  "--version is the second flag to try",
  "-f is only for a branch of your own",
  "Ünïcode from TypeScript: ação, ¿qué?, 中文记忆 🧠",
  "First line.\nSecond line.",
];
const fails = (code: string, action: Promise<unknown>, says = "") =>
  assert.rejects(
    action,
    (error) => error instanceof MemoryFailed && error.code === code && error.message.includes(says),
  );

if (process.argv[2] === "garbled") {
  await fails("no_reply", recall("anybody there", AGENT));
} else if (process.argv[2] === "down") {
  await fails("unavailable", remember("Nobody can save this now.", AGENT));
  await fails("unavailable", recall("anybody there", AGENT));
  await fails("unavailable", capture([{ role: "user", text: "Is anybody there?" }], AGENT));
} else {
  for (const [number, text] of TEXTS.entries()) {
    const ref = await remember(text, AGENT, `typescript-${number}`);
    assert.equal(await remember(text, AGENT, `typescript-${number}`), ref, "a retry saved twice");
    const found = (await recall(text, AGENT)).memories.find((memory) => memory.ref === ref);
    assert.equal(found?.text, text);
  }
  const talk: Message[] = TEXTS.map((text) => ({ role: "user", text }));
  const options = { session: "check", key: "typescript-talk" };
  const episode = await capture(talk, AGENT, options);
  assert.equal(await capture(talk, AGENT, options), episode);
  const get = ["get", episode, "--agent", AGENT, "--format", "json"];
  const stored = JSON.stringify(JSON.parse(execFileSync("agent-memory", get, { encoding: "utf8" })));
  for (const text of TEXTS) assert.ok(stored.includes(JSON.stringify(text).slice(1, -1)), text);
  await fails("invalid_input", remember("short", AGENT));
  // The command line's hint says what to do.
  await fails("invalid_input", recall("anybody there", "nobody"), "agent-memory init");
}
console.log("typescript ok", ...process.argv.slice(2));
