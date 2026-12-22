// Fills a running agent-memoryd with two invented agents, so that every view has something to show.
//   AGENT_MEMORYD=target/release/agent-memoryd node demo/seed.mjs
// Commands go to the server of this environment as its owner. Use a throwaway data root.
import { execFileSync } from 'node:child_process';

const bin = process.env.AGENT_MEMORYD ?? 'agent-memoryd';
const day = (ago) => new Date(Date.now() - ago * 86_400_000).toISOString();

function op(words, agent, input, session) {
  const args = [...words.split(' '), '--format', 'json', '--input-json', JSON.stringify(input)];
  if (agent) args.push('--agent', agent);
  if (session) args.push('--session', session);
  const out = JSON.parse(execFileSync(bin, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }));
  return out.data ?? out;
}

/** Remembers `text` as true since `ago` days; returns its ref. */
function learn(agent, ago, text, more = {}) {
  const { triple, session, ...rest } = more;
  const [subject, predicate, object] = triple ?? [];
  const input = { text, valid_from: day(ago), ...(triple && { triple: { subject, predicate, object } }), ...rest };
  return op('remember', agent, input, session).written[0].ref;
}

const talk = (agent, session, ...turns) =>
  op(
    'capture',
    agent,
    { events: [{ episode: { messages: turns.map((text, i) => ({ role: i % 2 ? 'assistant' : 'user', text })) } }] },
    session,
  );

function atlas() {
  const a = 'agt_atlas';
  op('agent create', '', { agent_id: a, display_name: 'Atlas, release engineer' });
  const host = learn(a, 610, 'Checkout runs on Heroku.', { triple: ['Checkout', 'RUNS_ON', 'Heroku'] });
  const host2 = learn(a, 340, 'Checkout runs on Fly.io.', { triple: ['Checkout', 'RUNS_ON', 'Fly.io'], replaces: host });
  learn(a, 95, 'Checkout runs on Kubernetes.', {
    triple: ['Checkout', 'RUNS_ON', 'Kubernetes'],
    replaces: host2,
    session: 'cluster-move',
  });
  const day1 = learn(a, 520, 'Releases go out on Fridays after the stand-up.', { about: ['release train'] });
  learn(a, 270, 'Releases go out on Tuesdays after the stand-up.', { about: ['release train'], replaces: day1 });
  learn(a, 430, 'Checkout keeps its orders in Postgres.', { triple: ['Checkout', 'USES', 'Postgres'] });
  learn(a, 400, 'The search service keeps its index in Postgres.', { triple: ['Search', 'USES', 'Postgres'] });
  learn(a, 220, 'Checkout sends its events through Kafka.', { triple: ['Checkout', 'PUBLISHES_TO', 'Kafka'] });
  learn(a, 210, 'Billing reads payment events from Kafka.', { triple: ['Billing', 'READS_FROM', 'Kafka'] });
  learn(a, 205, 'Billing keeps invoices in Postgres.', { triple: ['Billing', 'USES', 'Postgres'] });
  learn(a, 180, 'Priya Raman owns Billing.', { triple: ['Priya Raman', 'OWNS', 'Billing'], entity_kinds: { 'Priya Raman': 'person' } });
  learn(a, 175, 'Tomás Rivas owns Checkout.', { triple: ['Tomás Rivas', 'OWNS', 'Checkout'], entity_kinds: { 'Tomás Rivas': 'person' } });
  learn(a, 160, 'Grafana alerts for Checkout go to the on-call phone.', { triple: ['Grafana', 'WATCHES', 'Checkout'] });
  learn(a, 150, 'Grafana alerts for Billing go to the payments channel.', { triple: ['Grafana', 'WATCHES', 'Billing'] });
  learn(a, 88, 'A migration that rewrites the orders table locked Checkout for nine minutes. Add the column first and backfill later.', {
    kind: 'lesson',
    about: ['Checkout', 'Postgres'],
    outcome: 'failure',
    session: 'cluster-move',
  });
  learn(a, 60, 'Billing tests fail on macOS because its rounding mode differs from Linux.', { kind: 'lesson', about: ['Billing'] });
  learn(a, 45, 'Priya prefers a written summary over a call after an incident.', { kind: 'preference', about: ['Priya Raman'] });
  learn(a, 30, 'Version 4.2 of Checkout was released without an incident.', { kind: 'event', about: ['Checkout'], outcome: 'success' });
  learn(a, 20, 'The staging cluster has three nodes.', { triple: ['Staging cluster', 'HAS_NODES', 'three'] });
  learn(a, 12, 'The staging cluster has five nodes.', { triple: ['Staging cluster', 'HAS_NODES', 'five'] });
  learn(a, 6, 'Search moves to its own database next quarter.', { about: ['Search'] });
  op('rule add', a, { rule: { text: 'Never deploy on a public holiday.', polarity: 'forbid', target: 'deploy', scope: 'always', key: 'no-holiday-deploys' } });
  op('rule add', a, { rule: { text: 'Ask for a second review before changing Billing.', polarity: 'require', target: 'Billing', scope: 'on_match', key: 'billing-review' } });
  talk(
    a,
    'port-change',
    'Quick update from the platform sync.',
    'Sure, what changed?',
    'The billing-api service now listens on port 9443. The old port 8443 is closed.',
    'Thanks for the update, I have that recorded.',
  );
}

function nora() {
  const a = 'agt_nora';
  op('agent create', '', { agent_id: a, display_name: 'Nora, personal assistant' });
  const home = learn(a, 700, 'Lucía vive en Valencia.', { triple: ['Lucía', 'LIVES_IN', 'Valencia'], entity_kinds: { Lucía: 'person' } });
  learn(a, 130, 'Lucía vive en Bilbao.', { triple: ['Lucía', 'LIVES_IN', 'Bilbao'], replaces: home, session: 'mudanza' });
  const work = learn(a, 640, 'Lucía trabaja en una librería.', { triple: ['Lucía', 'WORKS_AT', 'librería'] });
  learn(a, 120, 'Lucía trabaja en el archivo municipal.', { triple: ['Lucía', 'WORKS_AT', 'archivo municipal'], replaces: work, session: 'mudanza' });
  learn(a, 380, 'João é irmão da Lucía.', { triple: ['João', 'BROTHER_OF', 'Lucía'], entity_kinds: { João: 'person' } });
  learn(a, 300, 'João mora em Lisboa.', { triple: ['João', 'LIVES_IN', 'Lisboa'] });
  learn(a, 200, 'João prefere viajar de trem.', { kind: 'preference', about: ['João'] });
  learn(a, 90, 'Lucía is allergic to walnuts.', { about: ['Lucía'], triple: ['Lucía', 'ALLERGIC_TO', 'walnuts'] });
  learn(a, 40, 'The dentist appointment is on the first Monday of the month.', { kind: 'event', about: ['dentist'] });
  learn(a, 15, 'Lucía wants reminders the evening before, not in the morning.', { kind: 'preference', about: ['Lucía'] });
  op('rule add', a, { rule: { text: 'Never book anything with walnuts for Lucía.', polarity: 'forbid', target: 'Lucía', scope: 'on_match', key: 'no-walnuts' } });
  talk(a, 'viagem', 'O João trocou o trem pelo avião recentemente: agora prefere viajar de avião.', 'Entendido, vou lembrar disso.', 'Obrigada!');
}

/** What the agents ask through a day, so that the overview has numbers. */
function use() {
  const ask = (agent, query) => op('recall', agent, { query });
  for (const q of [
    'What does Checkout run on?',
    'Who owns Billing?',
    'What day do releases go out?',
    'Where does Checkout keep orders?',
    'How many nodes does the staging cluster have?',
    'What is the name of the office dog?',
    'Which port does billing-api use?',
    'Who approved the travel budget?',
  ])
    ask('agt_atlas', q);
  for (const q of ['¿Dónde vive Lucía?', 'Onde mora o João?', 'What is Lucía allergic to?', '¿Cuál es el teléfono de João?']) ask('agt_nora', q);
}

atlas();
nora();
// The background work of all this writing would slow the questions down.
await new Promise((done) => setTimeout(done, 6000));
for (let i = 0; i < 3; i++) use();
console.log('seeded agt_atlas and agt_nora');
