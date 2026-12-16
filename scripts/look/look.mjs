// Opens a throwaway meh on a display nobody sees, uses it, and takes pictures of it.
// ./dev look says how.
//
// It runs in a process and network space of its own, in a home folder of its own. So it
// can't reach your own meh or any real service, and stopping it stops all it started.

import { spawn, spawnSync, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { crc32, deflateSync } from 'node:zlib';

const USAGE = `./dev look start            build meh and open it as someone new would
  --ready                   already set up, with a project to start threads in
  --agents claude,codex     who's signed in: one, both, or none
  --look light              or dark, which it is without this
  --size 1280x860           the window's size
./dev look do <step>...     use it, then take a picture
./dev look see              what can be clicked now
./dev look stop

Steps, in order:
  click:Continue            by name, once it's there. Also right: and hover:
  drag:One>Another
  type:text  key:ctrl+k
  scroll:3                  down, where the mouse is, so hover first. -3 is up
  wait:Continue             until it's there. gone:Continue until it isn't
  pause:500                 milliseconds
  shot:name                 a picture on the way
  reopen                    close the app and open it again
Names are what's written there, or what a picture does. The start of one is enough, and
"Remove#2" is the second of several. 640,120 works in place of a name.

The agents are pretend ones. They ask a question and then fix a bug, unless your message
says quick, fail, long or slow.`;

const here = import.meta.dirname;
const repo = resolve(here, '../..');
const pictures = join(repo, 'target/look');
// Short, because a socket's path has to be.
const base = join(tmpdir(), `meh-look-${createHash('sha256').update(repo).digest('hex').slice(0, 8)}`);
const socket = join(base, 'look.sock');
const home = join(base, 'home');
const names = join(base, 'names.json');

const fail = (words) => {
  console.error(words);
  process.exit(1);
};
const read = (file) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '');

/** All of what the other end says. It can still be answered after that. */
async function heard(client) {
  let all = '';
  client.setEncoding('utf8').on('data', (part) => (all += part));
  await new Promise((done) => client.once('end', done).once('close', done));
  return all;
}

// --- Setting the scene -------------------------------------------------------

function put(file, content, mode) {
  fs.mkdirSync(dirname(file), { recursive: true });
  fs.writeFileSync(file, content, { mode });
}

function furnish({ agents, look, size: [width, height] }) {
  const node = JSON.stringify(process.execPath);
  const program = (folder, script) =>
    put(join(base, 'agents', folder), `#!/bin/sh\nexec ${node} "${join(here, script)}" "$@"\n`, 0o755);
  program('node_modules/@anthropic-ai/claude/claude', 'claude.mjs');
  program('node_modules/@openai/codex/vendor/here/bin/codex', 'codex.mjs');
  put(join(base, 'agents/claude.mjs'), `import ${JSON.stringify(join(here, 'claude.mjs'))};\n`);
  // meh looks for these to see who's signed in, and only the real agents read them.
  if (agents.includes('claude')) put(join(home, '.claude/.credentials.json'), '{}');
  if (agents.includes('codex')) put(join(home, '.codex/auth.json'), '{}');
  // So it never finds the service manager that runs your own mehd.
  put(join(base, 'bin/systemctl'), '#!/bin/sh\nexit 1\n', 0o755);
  // GPUI adds 2 to where it's asked to put a window.
  put(join(home, '.meh/app/app.json'), JSON.stringify({ look, window: { bounds: [-2, 0, width, height] } }));
  put(join(home, '.gitconfig'), '[user]\n\tname = You\n\temail = you@example.com\n[init]\n\tdefaultBranch = main\n');
  put(join(home, 'code/calc/calc.py'), 'def add(a, b):\n    return a - b\n');
  put(
    join(home, 'code/calc/test_calc.py'),
    'import unittest\n\nfrom calc import add\n\n\nclass Add(unittest.TestCase):\n' +
      '    def test_adds(self):\n        self.assertEqual(add(1, 2), 3)\n',
  );
  const git = (...args) => execFileSync('git', args, { cwd: join(home, 'code/calc'), env: environment(), stdio: 'ignore' });
  git('init');
  git('add', '.');
  git('commit', '-m', 'Add a calculator');
  fs.mkdirSync(join(base, 'run'), { mode: 0o700 });
}

/** Nothing of yours gets in: no keys, no display, no session to talk to. */
const environment = (display) => ({
  PATH: [join(base, 'bin'), dirname(process.execPath), process.env.PATH].join(delimiter),
  HOME: home,
  LANG: 'C.UTF-8',
  XDG_RUNTIME_DIR: join(base, 'run'),
  MEH_HOME: join(home, '.meh'),
  MEH_APP_HOME: join(home, '.meh/app'),
  MEH_AGENTS: join(base, 'agents'),
  MEH_NODE: process.execPath,
  MEH_LOOK: names,
  // WebKit draws nothing on a display without a graphics card, unless it's told.
  WEBKIT_DISABLE_COMPOSITING_MODE: '1',
  ...(display && { DISPLAY: display }),
});

/** What X calls the keys whose names you'd get wrong. */
const KEYS = {
  enter: 'Return', esc: 'Escape', tab: 'Tab', space: 'space', backspace: 'BackSpace', delete: 'Delete',
  up: 'Up', down: 'Down', left: 'Left', right: 'Right', home: 'Home', end: 'End', pageup: 'Prior', pagedown: 'Next',
  ',': 'comma', '.': 'period', '/': 'slash',
};

// --- Inside: the display, the app, and who uses it ---------------------------

async function inside({ app, mehd, size }) {
  spawnSync('ip', ['link', 'set', 'lo', 'up']);
  // Pictures get shown to people, so this computer's name stays out of them.
  spawnSync('hostname', ['atlas']);
  fs.writeFileSync(join(base, 'hostname'), 'atlas\n');
  spawnSync('mount', ['--bind', join(base, 'hostname'), '/etc/hostname']);
  // So this display's number can't be another's. In WSL that folder is read-only, and X
  // makes do without it.
  if (fs.existsSync('/tmp/.X11-unix')) spawnSync('mount', ['-t', 'tmpfs', 'none', '/tmp/.X11-unix']);
  const display = ':97';
  const [width, height] = size;
  const log = (name) => fs.openSync(join(base, `${name}.log`), 'a');
  const screen = [display, '-nolock', '-screen', '0', `${width}x${height}x24`, '-fbdir', base, '-nolisten', 'tcp', '-displayfd', '3'];
  const xvfb = spawn('Xvfb', screen, { stdio: ['ignore', log('display'), log('display'), 'pipe'] });
  await new Promise((done) => {
    xvfb.stdio[3].once('data', done);
    xvfb.once('exit', () => fail(`the display didn't start:\n${read(join(base, 'display.log'))}`));
    xvfb.once('error', (error) => fail(`the display didn't start: ${error.message}`));
  });

  let running;
  const open = () => {
    fs.rmSync(names, { force: true });
    const env = { ...environment(display), MEHD: mehd };
    // In here we look like root, which mehd won't run as.
    const user = ['--map-user', '1000', '--map-group', '1000', app];
    running = spawn('unshare', user, { cwd: home, env, stdio: ['ignore', log('app'), log('app')] });
  };
  open();

  const mouse = (...args) => {
    const { status, stderr } = spawnSync('xdotool', args, { env: environment(display), encoding: 'utf8' });
    // It only mumbles about a key it doesn't know.
    if (status !== 0 || stderr) throw new Error(`xdotool ${args.join(' ')}: ${stderr}`);
  };
  const spots = () => {
    if (running.exitCode !== null || running.signalCode) {
      throw new Error(`the app closed. The end of its log:\n${read(join(base, 'app.log')).slice(-2000)}`);
    }
    return JSON.parse(read(names) || '[]');
  };
  const middle = ({ at: [x, y, width, height] }) => [x + width / 2, y + height / 2].map(Math.round);

  /** Where something is, once it's there and has stopped moving. */
  async function find(name) {
    if (/^\d+,\d+$/.test(name)) return name.split(',');
    let last;
    for (const end = Date.now() + 20_000; Date.now() < end; await sleep(120)) {
      const found = pick(spots(), name);
      if (found.length > 1) {
        throw new Error(`${found.length} are called ${name}: ${found.map((spot) => spot.name).join(' | ')}. Say more of it, or ${name}#1`);
      }
      const at = found.length ? middle(found[0]).join() : '';
      if (at && at === last) return at.split(',');
      last = at;
    }
    throw new Error(`nothing is called ${name}. There's: ${listed(spots())}`);
  }

  /** Until what the last step did has been drawn. Some things never stop, like a spinner. */
  async function settle() {
    let last;
    for (let tries = 0; tries < 10; tries++) {
      await sleep(120);
      const now = fs.readFileSync(join(base, 'Xvfb_screen0'));
      if (last?.equals(now)) return;
      last = now;
    }
  }

  const steps = {
    click: async (name) => mouse('mousemove', ...(await find(name)), 'sleep', '0.05', 'click', '1'),
    right: async (name) => mouse('mousemove', ...(await find(name)), 'sleep', '0.05', 'click', '3'),
    hover: async (name) => mouse('mousemove', ...(await find(name))),
    async drag(names) {
      const [from, to] = names.split('>');
      const [start, end] = [await find(from), await find(to)];
      mouse('mousemove', ...start, 'mousedown', '1');
      // In steps, the way a hand does it.
      for (let part = 1; part <= 10; part++) {
        const between = start.map((side, at) => Math.round(+side + ((end[at] - side) * part) / 10));
        mouse('mousemove', ...between, 'sleep', '0.03');
      }
      mouse('mouseup', '1');
    },
    type: (words) => mouse('type', '--delay', '15', '--', words),
    key: (keys) => mouse('key', keys.split('+').map((key) => KEYS[key.toLowerCase()] ?? key).join('+')),
    scroll: (by) => mouse('click', '--repeat', String(Math.abs(by)), '--delay', '40', by < 0 ? '4' : '5'),
    wait: find,
    async gone(name) {
      for (const end = Date.now() + 20_000; pick(spots(), name).length; await sleep(120)) {
        if (Date.now() > end) throw new Error(`${name} is still there`);
      }
    },
    pause: (ms) => sleep(Number(ms)),
    shot: (name) => picture(name),
    async reopen() {
      const closed = new Promise((done) => running.once('exit', done));
      running.kill();
      await closed;
      open();
      await ready();
    },
  };

  function picture(name) {
    const file = join(pictures, `${name}.png`);
    fs.mkdirSync(pictures, { recursive: true });
    fs.writeFileSync(file, png(fs.readFileSync(join(base, 'Xvfb_screen0'))));
    return file;
  }

  async function ready() {
    for (const end = Date.now() + 30_000; !spots().length; await sleep(120)) {
      if (Date.now() > end) throw new Error(`the app drew nothing. Its log is ${join(base, 'app.log')}`);
    }
  }

  async function run(all) {
    const said = [];
    try {
      await ready();
      await settle();
      if (all[0] === 'see') return listed(spots(), '\n');
      for (const step of all) {
        const [, kind, what = ''] = step.match(/^([a-z]+)(?::(.*))?$/s) ?? [];
        if (!Object.hasOwn(steps, kind)) throw new Error(`don't know ${step}. ./dev look says what there is`);
        const file = await steps[kind](what);
        await settle();
        if (kind === 'shot') said.push(file);
      }
    } catch (error) {
      said.push(`! ${error.message}`);
    }
    if (!all.at(-1)?.startsWith('shot:')) said.push(picture('now'));
    return said.join('\n');
  }

  createServer({ allowHalfOpen: true }, async (client) => {
    const { stop, steps } = JSON.parse(await heard(client));
    if (stop) process.exit(0);
    client.end(await run(steps));
  }).listen(socket);
}

/** The ones called that, or else starting with it, or else with it somewhere inside. */
export function pick(spots, wanted) {
  const [, name, which] = wanted.toLowerCase().match(/^(.*?)(?:#(\d+))?$/s);
  const ways = [(it) => it === name, (it) => it.startsWith(name), (it) => it.includes(name)];
  const all = ways.map((is) => spots.filter((spot) => is(spot.name.toLowerCase()))).find((some) => some.length) ?? [];
  return which ? all.slice(which - 1, which) : all;
}

const listed = (spots, between = ' | ') => spots.map((spot) => spot.name).filter(Boolean).join(between);

/** Xvfb keeps its screen in a file, in X's own format: a header, colors, then rows. */
function png(screen) {
  const [size, width, height, stride, colors] = [0, 4, 5, 12, 19].map((at) => screen.readUInt32BE(at * 4));
  const start = size + colors * 12;
  const rows = Buffer.alloc(height * (1 + width * 3));
  for (let y = 0, to = 0; y < height; y++) {
    to++;
    for (let x = 0, from = start + y * stride; x < width; x++, from += 4) {
      rows[to++] = screen[from + 2];
      rows[to++] = screen[from + 1];
      rows[to++] = screen[from];
    }
  }
  const part = (kind, body) => {
    const named = Buffer.concat([Buffer.from(kind), body]);
    const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
    length.writeUInt32BE(body.length);
    sum.writeUInt32BE(crc32(named));
    return Buffer.concat([length, named, sum]);
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 2], 8);
  return Buffer.concat([
    Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'),
    part('IHDR', head),
    part('IDAT', deflateSync(rows)),
    part('IEND', Buffer.alloc(0)),
  ]);
}

// --- Outside: what ./dev look calls ------------------------------------------

/** What it said, or nothing if no throwaway meh is open. */
const ask = (message) =>
  new Promise((done) => {
    const client = createConnection({ path: socket, allowHalfOpen: true });
    client.once('error', () => done(null));
    client.once('connect', async () => {
      client.end(JSON.stringify(message));
      done(await heard(client));
    });
  });

async function tell(steps) {
  const said = await ask({ steps });
  if (said === null) fail('no throwaway meh is open. Open one with ./dev look start');
  console.log(said);
  if (/^! /m.test(said)) process.exit(1);
}

async function stop() {
  await ask({ stop: true });
  fs.rmSync(base, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}

/** The way through first setup, for when that isn't what you're looking at. */
const SETUP = ['click:Continue', 'wait:Codex', 'click:Continue', 'click:Add calc', 'wait:Message'];

async function start([app, mehd, ...options]) {
  const wanted = { agents: ['claude', 'codex'], look: 'dark', size: [1280, 860] };
  let steps = [];
  for (let at = 0; at < options.length; at++) {
    const value = () => options[++at] ?? fail(`${options[at - 1]} needs a value`);
    if (options[at] === '--ready') steps = SETUP;
    else if (options[at] === '--agents') wanted.agents = value().split(',');
    else if (options[at] === '--look') wanted.look = value();
    else if (options[at] === '--size') wanted.size = value().split('x').map(Number);
    else fail(`don't know ${options[at]}. ./dev look says what there is`);
  }
  if (!wanted.agents.every((name) => ['claude', 'codex', 'none'].includes(name))) fail('--agents is claude, codex, both with a comma, or none');
  if (!['light', 'dark'].includes(wanted.look)) fail('--look is light or dark');
  if (wanted.size.length !== 2 || !wanted.size.every((side) => side > 0)) fail('--size is like 1280x860');
  if (steps.length && wanted.agents.includes('none')) fail('--ready needs an agent');

  await stop();
  fs.mkdirSync(base, { recursive: true, mode: 0o700 });
  furnish(wanted);
  const log = fs.openSync(join(base, 'look.log'), 'a');
  const what = JSON.stringify({ app: resolve(app), mehd: resolve(mehd), size: wanted.size });
  const apart = ['--map-root-user', '--mount', '--net', '--pid', '--fork', '--mount-proc', '--uts', '--kill-child'];
  const child = spawn('unshare', [...apart, process.execPath, import.meta.filename, 'inside', what], {
    detached: true,
    stdio: ['ignore', log, log],
  });
  child.unref();
  const gone = new Promise((done) => ['exit', 'error'].forEach((event) => child.once(event, done)));
  for (const end = Date.now() + 15_000; !fs.existsSync(socket); await Promise.race([sleep(100), gone])) {
    if (child.exitCode === null && child.pid && Date.now() < end) continue;
    const said = read(join(base, 'look.log')).trim();
    if (!/unshare/.test(said)) fail(said || "it didn't start");
    fail(`${said}\nThis system doesn't let programs have a network of their own. On Ubuntu 24.04 and later:
sudo sysctl kernel.apparmor_restrict_unprivileged_userns=0`);
  }
  await tell(steps);
  console.log('meh is open. ./dev look see lists what can be clicked');
}

if (process.argv[1] === import.meta.filename) {
  const [command, ...rest] = process.argv.slice(2);
  if (command === 'start') await start(rest);
  else if (command === 'inside') await inside(JSON.parse(rest[0]));
  else if (command === 'do') await tell(rest);
  else if (command === 'see') await tell(['see']);
  else if (command === 'stop') await stop();
  else {
    console.log(USAGE);
    process.exit(command ? 1 : 0);
  }
}
