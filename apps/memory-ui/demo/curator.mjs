#!/usr/bin/env node
// Stands in for the background model in the demo, so that its two conversations teach the same
// thing on every run: [curator] mode = "command", command = ["node", "<path>/demo/curator.mjs"].
import { readFileSync } from 'node:fs';

const asked = readFileSync(0, 'utf8');
const learn = (kind, text, about) => ({ action: 'add', kind, text, about });
const lessons = [
  ['port 9443', learn('fact', 'The billing-api service listens on port 9443. Port 8443 is closed.', ['billing-api', 'Billing'])],
  ['trocou o trem', learn('preference', 'João agora prefere viajar de avião.', ['João'])],
];
console.log(JSON.stringify({ actions: lessons.filter(([said]) => asked.includes(said)).map(([, a]) => a) }));
