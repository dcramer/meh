import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { createServer as createWebServer } from 'node:http';
import { createServer } from 'node:net';
import { delimiter, dirname, join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import * as github from './look/github.mjs';

const repo = resolve(import.meta.dirname, '..');
const look = join(repo, 'scripts/look');
const SHORT_ENOUGH_FOR_A_SOCKET = '/tmp';
export const base = join(SHORT_ENOUGH_FOR_A_SOCKET, `meh-ios-${createHash('sha256').update(repo).digest('hex').slice(0, 8)}`);
const home = join(base, 'home');
const second = join(base, 'second');
const pid = join(base, 'mehd.pid');
const secondPid = join(base, 'second.pid');
const githubPid = join(base, 'github.pid');
const itsGitHub = join(base, 'github');
const invitationsPid = join(base, 'invitations.pid');
const itsInvitations = join(base, 'invitations');
const EXTENSIONS = { '--browser': 'browser', '--simulator': 'ios-simulator' };

const fail = (words) => {
  console.error(words);
  process.exit(1);
};

const put = (file, content, mode) => {
  fs.mkdirSync(dirname(file), { recursive: true });
  fs.writeFileSync(file, content, { mode });
};

const environment = (home) => ({
  PATH: [join(base, 'bin'), dirname(process.execPath), '/usr/bin', '/bin', '/usr/sbin', '/sbin'].join(delimiter),
  HOME: home,
  LANG: 'C.UTF-8',
  MEH_HOME: join(home, '.meh'),
  MEH_APP_HOME: join(home, '.meh/app'),
  MEH_AGENTS: join(base, 'agents'),
  MEH_NODE: process.execPath,
  MEH_GITHUB: fs.readFileSync(itsGitHub, 'utf8'),
  MEH_PRETEND_INTERNET: '127.0.0.1:9',
  npm_config_prefer_offline: 'true',
});

function furnishBoth(mehd) {
  furnish(mehd);
  const origin = join(base, 'calc.git');
  const git = (...args) => execFileSync('git', args, { cwd: join(home, 'code/calc'), env: environment(home), stdio: 'ignore' });
  git('init', '--bare', origin);
  git('remote', 'add', 'origin', origin);
  git('push', '-u', 'origin', 'main');
  fs.cpSync(home, second, { recursive: true });
  fs.rmSync(join(second, 'code'), { recursive: true });
}

function furnish(mehd) {
  const node = JSON.stringify(process.execPath);
  const program = (folder, script) => put(join(base, 'agents', folder), `#!/bin/sh\nexec ${node} "${join(look, script)}" "$@"\n`, 0o755);
  program('node_modules/@anthropic-ai/claude/claude', 'claude.mjs');
  put(join(base, 'agents/node_modules/@anthropic-ai/claude-agent-sdk/package.json'), JSON.stringify({ claudeCodeVersion: '2.1.348' }));
  put(join(base, 'agents/claude.mjs'), `import ${JSON.stringify(join(look, 'claude.mjs'))};\n`);
  put(join(base, 'bin/tickets'), `#!/bin/sh\nexec ${node} "${join(look, 'tickets.mjs')}" "$@"\n`, 0o755);
  fs.mkdirSync(join(base, 'bin'), { recursive: true });
  fs.rmSync(join(base, 'bin/meh'), { force: true });
  fs.symlinkSync(mehd, join(base, 'bin/meh'));
  put(join(home, '.meh/accounts/claude/.credentials.json'), '{}');
  put(join(home, '.claude.json'), JSON.stringify({ mcpServers: { tickets: { command: 'tickets', env: { TICKETS_KEY: 'pretend' } } }, projects: { [join(home, 'code/calc')]: {} } }));
  put(join(home, '.gitconfig'), '[user]\n\tname = You\n\temail = you@example.com\n[init]\n\tdefaultBranch = main\n');
  put(join(home, 'code/calc/calc.py'), 'def add(a, b):\n    return a - b\n');
  put(
    join(home, 'code/calc/test_calc.py'),
    'import unittest\n\nfrom calc import add\n\n\nclass Add(unittest.TestCase):\n' + '    def test_adds(self):\n        self.assertEqual(add(1, 2), 3)\n',
  );
  const hasSkill = (name, about) => put(join(home, 'code/calc/.agents/skills', name, 'SKILL.md'), `---\nname: ${name}\ndescription: ${about}\n---\n`);
  hasSkill('changelog', 'Writes what changed since the last release, for the people who use it.');
  hasSkill('pr-writer', 'How this project describes its pull requests.');
  const git = (...args) => execFileSync('git', args, { cwd: join(home, 'code/calc'), env: environment(home), stdio: 'ignore' });
  git('init');
  git('add', '.');
  git('commit', '-m', 'Add a calculator');
}

const running = (pid) => {
  if (!fs.existsSync(pid)) return false;
  try {
    process.kill(Number(fs.readFileSync(pid, 'utf8')), 0);
    return true;
  } catch {
    return false;
  }
};

const end = (pid) => {
  if (running(pid)) process.kill(Number(fs.readFileSync(pid, 'utf8')), 'SIGTERM');
};

function stay(program, args, options, pid, name) {
  const log = fs.openSync(join(base, `${name}.log`), 'a');
  const child = spawn(program, args, { ...options, detached: true, stdio: ['ignore', log, log] });
  child.unref();
  put(pid, String(child.pid));
}

const run = (mehd, args, home, pid, name) => stay(resolve(mehd), args, { cwd: home, env: environment(home) }, pid, name);

async function startGitHub() {
  stay(process.execPath, [import.meta.filename, 'github'], { cwd: base }, githubPid, 'github');
  for (let tries = 0; tries < 100 && !fs.existsSync(itsGitHub); tries++) await sleep(50);
  if (!fs.existsSync(itsGitHub)) fail(`the pretend GitHub never started. What it said is in ${join(base, 'github.log')}`);
}

async function serveGitHub() {
  put(`${itsGitHub}.part`, await github.serve());
  fs.renameSync(`${itsGitHub}.part`, itsGitHub);
}

function fetchBrowserTools() {
  const { mcpServers } = JSON.parse(fs.readFileSync(join(repo, 'extensions/browser/mcp.json'), 'utf8'));
  const [command, ...args] = mcpServers.browser.args.slice(mcpServers.browser.args.indexOf('npx'));
  const env = { ...environment(home), npm_config_cache: join(home, '.meh/extensions/cache/browser/npm') };
  try {
    execFileSync(command, [...args, '--version'], { cwd: home, env, stdio: ['ignore', 'ignore', 'inherit'] });
  } catch (cause) {
    fail(`npm couldn't fetch the browser's tools: ${cause.message}`);
  }
}

function newLink() {
  const said = execFileSync(join(base, 'bin/meh'), ['setup', 'code', '--json'], { env: environment(home), encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  const { addresses, link } = JSON.parse(said);
  return addresses?.length ? link : '';
}

async function startInvitations() {
  stay(process.execPath, [import.meta.filename, 'invitations'], { cwd: base }, invitationsPid, 'invitations');
  for (let tries = 0; tries < 100 && !fs.existsSync(itsInvitations); tries++) await sleep(50);
  if (!fs.existsSync(itsInvitations)) fail(`nothing gives invitations. What it said is in ${join(base, 'invitations.log')}`);
}

function serveInvitations() {
  const server = createWebServer((_, answer) => answer.end(newLink()));
  server.listen(0, '127.0.0.1', () => {
    put(`${itsInvitations}.part`, `http://127.0.0.1:${server.address().port}/`);
    fs.renameSync(`${itsInvitations}.part`, itsInvitations);
  });
}

const startSecond = (mehd) => run(mehd, [], second, secondPid, 'second');

function deletePhones() {
  const data = join(home, '.meh/extensions/data');
  if (!fs.existsSync(data)) return;
  const server = join(repo, 'extensions/ios-simulator/server.mjs');
  const all = fs.readdirSync(data).map((thread) => join(data, thread, 'ios-simulator'));
  for (const its of all.filter((its) => fs.existsSync(join(its, 'phones.json')))) {
    execFileSync(process.execPath, [server], { env: { ...process.env, PLUGIN_DATA: its, MEH_CACHE: base, MEH_CLEAN_UP: '1' }, stdio: ['ignore', 'ignore', 'inherit'] });
  }
}

async function stop() {
  const all = [secondPid, pid, githubPid, invitationsPid];
  all.forEach(end);
  for (let tries = 0; tries < 100 && all.some(running); tries++) await sleep(50);
  deletePhones();
  fs.rmSync(base, { recursive: true, force: true });
}

const CROCKFORD = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';

export function ulid(now = Date.now(), random = crypto.getRandomValues(new Uint8Array(16))) {
  let time = '';
  for (let left = now, at = 0; at < 10; at++, left = Math.floor(left / 32)) time = CROCKFORD[left % 32] + time;
  return time + [...random].map((byte) => CROCKFORD[byte % 32]).join('');
}

const isFree = (port) =>
  new Promise((done) => {
    const server = createServer().once('error', () => done(false));
    server.listen(port, '127.0.0.1', () => server.close(() => done(true)));
  });

export const AWAY_FROM_YOURS = [7480, 7500];

async function freePort() {
  for (let port = AWAY_FROM_YOURS[0]; port < AWAY_FROM_YOURS[1]; port++) if (await isFree(port)) return port;
  fail(`ports ${AWAY_FROM_YOURS.join(' to ')} are all taken`);
}

async function start(mehd, director, ...options) {
  const extensions = options.map((option) => EXTENSIONS[option] ?? fail(`${option} is none of ${Object.keys(EXTENSIONS).join(', ')}`));
  await stop();
  fs.mkdirSync(base, { mode: 0o700 });
  await startGitHub();
  furnishBoth(resolve(mehd));
  const port = await freePort();
  const config = { device: ulid(), name: 'atlas', role: { role: 'gateway', listen: ['127.0.0.1'], port } };
  put(join(home, '.meh/meh.json'), JSON.stringify(config, null, 2), 0o600);
  fs.chmodSync(join(home, '.meh'), 0o700);
  run(mehd, ['--gateway', '--listen', '127.0.0.1'], home, pid, 'mehd');
  let link = '';
  for (let tries = 0; tries < 120 && !link; tries++) {
    await sleep(250);
    if (!running(pid)) fail(`mehd stopped. What it said is in ${join(base, 'mehd.log')}`);
    try {
      link = newLink();
    } catch {}
  }
  if (!link) fail(`mehd never gave a code. What it said is in ${join(base, 'mehd.log')}`);
  if (!link.includes(`:${port}/`)) {
    await stop();
    fail(`mehd chose another port than ${port}, so it was stopped: ${link}`);
  }
  const phone = execFileSync(resolve(director), [link, join(second, '.meh'), ...extensions], { env: environment(home), encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
  if (extensions.includes('browser')) fetchBrowserTools();
  startSecond(mehd);
  await startInvitations();
  if (!phone.includes(`:${port}/`)) fail(`the gateway isn't on port ${port}, so this stops: ${phone}`);
  console.log(`a gateway with pretend agents is running, on ${phone.split('#')[0]}. mise ios look stop ends it`);
}

if (process.argv[1] === import.meta.filename) {
  const [command, ...rest] = process.argv.slice(2);
  if (command === 'start') await start(...rest);
  else if (command === 'stop') await stop();
  else if (command === 'second-off') end(secondPid);
  else if (command === 'second-on') startSecond(...rest);
  else if (command === 'github') await serveGitHub();
  else if (command === 'invitations') serveInvitations();
  else if (command === 'where') console.log(base);
  else fail('start <mehd> <director> [--browser] [--simulator], stop, second-off, second-on <mehd> or where');
}
