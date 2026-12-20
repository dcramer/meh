import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [udid, bundle, invitation, out, device = 'phone'] = process.argv.slice(2);
if (!out) {
  console.error('usage: ios-qa.mjs <simulator> <bundle> <invitation> <folder> [phone|iPad]');
  process.exit(2);
}

const shots = join(out, 'shots');
const homes = join(out, 'homes');
mkdirSync(shots, { recursive: true });
mkdirSync(homes, { recursive: true });

const simctl = (...args) => execFileSync('xcrun', ['simctl', ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
const pause = (ms) => new Promise((done) => setTimeout(done, ms));

let folder;
let asked = 0;
let taken = 0;
let launches = 0;
const steps = [];

function launch({ paired, look = 'dark' }) {
  launches += 1;
  folder = join(out, `drive-${launches}`);
  rmSync(folder, { recursive: true, force: true });
  mkdirSync(folder, { recursive: true });
  asked = 0;
  simctl('ui', udid, 'appearance', look);
  try { simctl('terminate', udid, bundle); } catch {}
  try { simctl('spawn', udid, 'defaults', 'delete', bundle, 'theme'); } catch {}
  const home = join(homes, String(launches));
  const args = ['-MehDrive', folder, '-MehHome', home];
  if (paired) args.push('-MehPair', invitation);
  simctl('launch', udid, bundle, ...args);
}

async function ask(command) {
  asked += 1;
  const name = String(asked).padStart(4, '0');
  const file = join(folder, `${name}.json`);
  writeFileSync(`${file}.tmp`, JSON.stringify(command));
  renameSync(`${file}.tmp`, file);
  const done = join(folder, `${name}.done.json`);
  const until = Date.now() + ((command.within ?? 20) + 20) * 1000;
  while (!existsSync(done)) {
    if (Date.now() > until) throw new Error(`the app never answered ${JSON.stringify(command)}. Is it still running?`);
    await pause(100);
  }
  const answer = JSON.parse(readFileSync(done, 'utf8'));
  if (!answer.ok) {
    const error = new Error(answer.error);
    error.seen = answer.seen;
    throw error;
  }
  return answer;
}

async function shoot(name) {
  taken += 1;
  const file = join(shots, `${String(taken).padStart(2, '0')}-${name}.png`);
  try {
    simctl('io', udid, 'screenshot', file);
  } catch (error) {
    const screens = [...String(error.stderr).matchAll(/--display=(\S+)\s.*?(\d+x\d+)/g)];
    if (!screens.length) throw error;
    const { pixels } = await ask({ do: 'look' });
    const lit = screens.find(([, , size]) => size === pixels);
    if (!lit) throw new Error(`no screen is ${pixels}: ${screens.map(([, id, size]) => `${id} ${size}`).join(', ')}`);
    simctl('io', udid, 'screenshot', `--display=${lit[1]}`, file);
  }
  return file;
}

const tap = (name, more = {}) => ask({ do: 'tap', name, ...more });
const tapText = (text, more = {}) => ask({ do: 'tap', text, ...more });
const act = (name, text) => ask({ do: 'act', name, text });
const see = (name, more = {}) => ask({ do: 'see', name, ...more });
const seeText = (text, more = {}) => ask({ do: 'see', text, ...more });
const gone = (name) => ask({ do: 'gone', name });
const type = (name, text, more = {}) => ask({ do: 'type', name, text, ...more });
const page = (text, within = 30) => ask({ do: 'page_see', text, within });
const pageTap = (text) => ask({ do: 'page_tap', text });
const settle = () => pause(600);
const looks = (text) => ask({ do: 'look', text, within: 5 });
const OVERLOADED = 'Deploy the docs, failed, unread, Overloaded';
let columns = false;
const SHOW = ['Show the sidebar', 'Threads'];
const HIDE = ['Hide the sidebar', 'Hide the list'];
const now = async (names) => (await ask({ do: 'tree' })).tree.find((one) => names.includes(one.name))?.name;
const showSidebar = async () => {
  const show = columns ? undefined : await now(SHOW);
  if (show) await tap(show);
  await see('Jump to anything');
};
const choose = async (theme) => {
  await tap('Theme');
  await tap(theme);
  await gone('Search themes');
};
const openBell = async () => {
  await showSidebar();
  const { tree } = await ask({ do: 'tree' });
  await tap(tree.find((one) => one.name.startsWith('Notifications')).name);
};

async function step(name, body) {
  const started = Date.now();
  try {
    await body();
    await settle();
    await shoot(name);
    steps.push({ name, ok: true, seconds: (Date.now() - started) / 1000 });
  } catch (error) {
    const picture = await shoot(`${name}-failed`).catch((trouble) => trouble.message);
    steps.push({ name, ok: false, error: error.message, picture });
    writeFileSync(join(out, 'seen.json'), JSON.stringify(error.seen ?? [], null, 2));
    throw error;
  }
}

async function flow() {
  launch({ paired: false });
  await step('pair', () => seeText(`Pair this ${device}`, { within: 30 }));
  await step('pair-wrong-link', async () => {
    await type('Link', 'K7Q4M2');
    await tap('Pair');
    await seeText('Paste the link from Add device');
  });
  await step('paired', async () => {
    await ask({ do: 'dismiss_keyboard' });
    await ask({ do: 'open_link', text: invitation.replace('https://', 'meh://pair/') });
    await see('Jump to anything', { within: 30 });
    const row = await see('Fix add so the tests pass');
    if (!row.label.endsWith('needs you')) throw new Error(`the row says "${row.label}", not that it needs you`);
  });
  await step('bell', async () => {
    await tap('Notifications, needs you');
    await seeText(OVERLOADED);
    await see('Show all');
  });
  await step('bell-all', async () => {
    await tap('Show all');
    await seeText('Today');
    await seeText(OVERLOADED);
  });
  await step('bell-read', async () => {
    await tap('Back');
    await tap('Mark all as read');
    await ask({ do: 'gone', text: OVERLOADED });
    await seeText('needs you, Should I fix');
  });
  await step('bell-all-read', async () => {
    await tap('Show all');
    await seeText('Deploy the docs, Overloaded');
  });
  await step('bell-unread', async () => {
    await act('Deploy the docs', 'Mark as unread');
    await seeText(OVERLOADED);
    await tap('Back');
    await seeText(OVERLOADED);
  });
  await step('bell-clear', async () => {
    await tap('Show all');
    await tap('Clear all');
    await ask({ do: 'gone', text: OVERLOADED });
    await gone('Clear all');
    await seeText('needs you, Should I fix');
  });
  await step('bell-seen', async () => {
    await tap('Back');
    const show = await now(SHOW);
    if (show && !(await now(HIDE))) await tap(show);
    await see('Notifications');
  });
  await step('question', async () => {
    await tap('Fix add so the tests pass');
    await page('Should I fix');
    columns = Boolean(await now(HIDE));
    if (!columns) {
      await gone('Jump to anything');
      if (!(await now(SHOW))) throw new Error('nothing brings the list back');
    }
  });
  if (columns) {
    await step('sidebar-hidden', async () => {
      await tap(await now(HIDE));
      await gone('Jump to anything');
    });
    await step('sidebar-back', async () => {
      await tap(await now(SHOW));
      await see('Jump to anything');
      if (!(await now(HIDE))) throw new Error('nothing hides the list');
    });
  }
  await step('answered', async () => {
    await pageTap('Fix it in place');
    await page('adds now');
    await see('Next');
  });
  await step('next-thread', async () => {
    await tap('Next');
    await seeText('Add a subtract function');
    await page('Should I fix');
  });
  await step('typing', async () => {
    await type('Message', 'Write it again');
  });
  await step('typed-answer', async () => {
    await tap('Send');
    await page('Write it again');
  });
  await step('jump', async () => {
    await showSidebar();
    await tap('Jump to anything');
    await type('Jump to anything', 'deploy');
    await see('Deploy the docs');
  });
  await step('failed-thread', async () => {
    await tap('Deploy the docs');
    await page('Overloaded');
  });
  await step('new-thread', async () => {
    await showSidebar();
    await tap('New thread');
    await see('Project');
    await type('Message', 'Explain the tests');
  });
  await step('started', async () => {
    await tap('Send');
    await page('Explain the tests');
  });
  await step('settings', async () => {
    await ask({ do: 'dismiss_keyboard' });
    await showSidebar();
    await tap('Settings');
    await see('Theme');
  });
  await step('settings-light', async () => {
    await choose('Meh Light');
    await looks('light');
    const { value } = await see('Theme');
    if (value !== 'Meh Light') throw new Error(`The theme is ${value} after choosing Meh Light`);
  });
  await step('settings-dark', async () => {
    await choose('Meh Dark');
    await looks('dark');
  });
  await step('settings-system', async () => {
    await choose('System');
    await looks('dark');
  });
  await step('light-settings', async () => {
    simctl('ui', udid, 'appearance', 'light');
    await looks('light');
  });
  await step('light-sidebar', async () => {
    await showSidebar();
    await see('Fix add so the tests pass');
  });
  await step('light-thread', async () => {
    await tap('Add a subtract function');
    await page('Write it again');
  });
  await step('light-bell', async () => {
    await openBell();
    await see('Show all');
    await seeText('needs you, Should I fix');
  });
  await step('light-bell-all', async () => {
    await tap('Show all');
    await seeText('Today');
  });
  await step('light-bell-empty', async () => {
    await tapText('needs you, Should I fix');
    await pageTap('Fix it in place');
    await page('adds now');
    await openBell();
    await tap('Show all');
    await tap('Clear all');
    await seeText('No notifications.');
    await gone('Clear all');
  });
  await step('back-to-dark', async () => {
    simctl('ui', udid, 'appearance', 'dark');
    await looks('dark');
    await tap('Back');
    await showSidebar();
    await tap('Settings');
    await see('Add device');
  });
  await step('add-device', async () => {
    await tap('Add device');
    await see('Code');
  });
  await step('unpair-asks', async () => {
    await tap(`Unpair this ${device}`);
    await seeText(`Unpair this ${device}`, { within: 5 });
  });
  await step('unpaired', async () => {
    const all = (await ask({ do: 'tree' })).tree.filter((one) => one.label === `Unpair this ${device}` || one.name === `Unpair this ${device}`);
    if (all.length < 2) throw new Error('no confirmation appeared');
    await tapText(`Unpair this ${device}`);
    await seeText(`Pair this ${device}`, { within: 30 });
  });

}

let failed = false;
try {
  await flow();
} catch (error) {
  failed = true;
  if (!steps.length) console.log(`before the first step: ${error.message}`);
}
try { simctl('terminate', udid, bundle); } catch {}
writeFileSync(join(out, 'steps.json'), JSON.stringify(steps, null, 2));
for (const one of steps) console.log(`${one.ok ? 'ok ' : 'NO '} ${one.name}${one.ok ? '' : `: ${one.error}`}`);
if (failed) {
  console.log(`what was on screen: ${join(out, 'seen.json')}`);
  process.exit(1);
}
