// Walks through the page in a real browser against the seeded server, and keeps a picture of each view.
//   AGENT_MEMORYD=target/release/agent-memoryd node demo/check.mjs [pictures directory]
// Needs Playwright with Chromium, which is not a dependency of the page.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { createRequire } from 'node:module';

const { chromium } = createRequire(import.meta.url)('playwright');
const out = process.argv[2] ?? 'demo/pictures';
mkdirSync(out, { recursive: true });
const address = execFileSync(process.env.AGENT_MEMORYD ?? 'agent-memoryd', ['ui', 'login'], { encoding: 'utf8' }).trim();

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
const page = await context.newPage();
page.setDefaultTimeout(8000);
const problems = [];
page.on('console', (m) => ['error', 'warning'].includes(m.type()) && problems.push(m.text()));
page.on('pageerror', (e) => problems.push(e.message));
const picture = async (name) => {
  await page.waitForTimeout(350); // the drawer's entrance
  await page.screenshot({ path: `${out}/${name}.png` });
};
const see = (what) => page.getByText(what).filter({ visible: true }).first().waitFor();
const at = () => new URL(page.url());

// Login: the code leaves the address, and the session outlives a reload.
await page.goto(address);
await page.getByRole('heading', { name: 'Overview' }).waitFor();
assert.equal(at().hash, '');
await page.reload();
await see('Memory banks');
await see('Atlas, release engineer');
await page.getByRole('radio', { name: '7 days' }).click();
assert.equal(at().searchParams.get('since'), '7d');
await page.waitForLoadState('networkidle');
await picture('overview-light');

// Memories: filters, the axis and the diff.
await page.keyboard.press('2');
await see('Drag the date to see what was true at another time');
await see('Kubernetes');
await picture('memories-light');
const handle = page.getByRole('slider');
const box = await handle.boundingBox();
await page.mouse.move(box.x + box.width / 2, box.y + 8);
await page.mouse.down();
await page.mouse.move(box.x - 190, box.y + 8, { steps: 8 });
await page.mouse.up();
await see('What was true on');
await page.waitForURL(/as_of=/);
await page.getByText('Heroku').first().waitFor({ state: 'visible' });
await picture('memories-as-of-light');
await page.getByRole('button', { name: 'Back to now' }).click();
await page.getByRole('searchbox', { name: 'Filter by words' }).fill('Billing');
await page.waitForURL(/q=Billing/);
await page.getByRole('searchbox', { name: 'Filter by words' }).fill('');
await page.waitForURL((u) => !u.searchParams.has('q'));
await page.getByRole('radio', { name: 'Conflicts' }).click();
await page.waitForLoadState('networkidle');
await picture('conflicts-light');

// Trace: from a conversation to the fact it taught, and its versions.
await page.getByRole('radio', { name: 'Current' }).click();
await page.getByRole('button', { name: /Checkout runs on.*Kubernetes/ }).click();
await see('How this belief changed');
await picture('trace-light');
await page.keyboard.press('Escape');
await page.waitForURL((u) => !u.searchParams.has('m'));

// Actions: pin, feedback, forget with its confirmation.
await page.getByRole('button', { name: /Search moves to its own database/ }).click();
const drawer = page.getByRole('dialog', { name: 'Memory' });
await drawer.getByRole('button', { name: 'Pin', exact: true }).click();
await drawer.getByRole('button', { name: 'Unpin' }).waitFor();
await drawer.getByRole('button', { name: 'Irrelevant' }).click();
await drawer.getByText('Marked irrelevant').first().waitFor();
await drawer.getByRole('button', { name: 'Forget…' }).click();
await see('Forget this memory?');
await picture('forget-light');
await page.keyboard.press('Escape');
await drawer.waitFor();
await drawer.getByRole('button', { name: 'Forget…' }).click();
await page.getByRole('button', { name: 'Forget', exact: true }).click();
await drawer.waitFor({ state: 'detached' });
await page.getByRole('button', { name: /Search moves to its own database/ }).waitFor({ state: 'detached' });

// Graph and dossier.
await page.keyboard.press('3');
await see('Most mentioned');
await picture('graph-light');
await page.getByRole('button', { name: /^Checkout, \d+ memories/ }).click();
await see('What is known');
await picture('dossier-light');

// ⌘K to the Recall lab, in three languages.
await page.keyboard.press('ControlOrMeta+k');
await page.getByRole('combobox', { name: '' }).last().fill('What does Checkout run on?');
await see('Ask “What does Checkout run on?”');
await picture('palette-light');
await page.keyboard.press('Enter');
await see('Memories, best first');
await picture('recall-light');
await page.getByLabel('Memory bank').selectOption('agt_nora');
for (const q of ['Onde mora o João?', '¿Dónde vive Lucía?']) {
  await page.getByLabel('Question, in any language').fill(q);
  await page.keyboard.press('ControlOrMeta+Enter');
  await page.locator('main').getByText(q, { exact: false }).nth(1).waitFor();
  await page.waitForLoadState('networkidle');
}

// The same views in the dark, and one on a phone.
await page.getByRole('button', { name: 'Dark theme' }).click();
await picture('recall-dark');
await page.getByLabel('Memory bank').selectOption('agt_atlas');
for (const [key, name] of [['1', 'overview'], ['2', 'memories'], ['3', 'graph']]) {
  await page.locator('body').click({ position: { x: 100, y: 500 } });
  await page.keyboard.press(key);
  await page.waitForLoadState('networkidle');
  await picture(`${name}-dark`);
}
await page.goto(`${at().origin}/memories?agent=agt_atlas&q=9443`);
await page.locator('[data-row]').first().click();
await see('Where it came from');
await picture('trace-dark');
await page.setViewportSize({ width: 390, height: 844 });
await page.goto(`${at().origin}/memories?agent=agt_atlas`);
await see('Memories');
await picture('phone-dark');
assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'the page scrolls sideways on a phone');

// Logging out ends it.
await page.getByRole('button', { name: 'Log out' }).click();
await see('See every bank');
await page.reload();
await see('See every bank');
await picture('login-dark');

await browser.close();
const unexpected = problems.filter((p) => !p.includes('401'));
assert.deepEqual(unexpected, [], 'the console stays clean');
console.log(`every view works; pictures in ${out}`);
