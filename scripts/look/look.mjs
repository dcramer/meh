import { spawn, spawnSync, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import * as connectors from './connectors.mjs';
import * as dibs from './dibs.mjs';
import * as publicArtifacts from './public_artifacts.mjs';
import * as github from './github.mjs';
import { png } from './png.mjs';

const USAGE = `mise look start            build meh and open it as someone new would
  --ready                  already set up, with a project to start threads in
  --projects web,api       more projects than calc, by the names you give them
  --many 100               pretend there are 100 more devices, profiles, projects and connectors.
                           They're only in the app, so nothing runs on them
  --agents claude,codex    who's signed in: any of them, antigravity too, or none
  --theme dracula          or meh_light and others. It's meh_dark without this
  --size 1280x860          the window's size
  --wsl Ubuntu,Debian      as on Windows, with these systems in WSL. The first is the default
  --ssh forge,office       devices you can reach with SSH. meh gets installed on them for real.
                           One whose name starts with mac says it is a Mac
  --signed-in forge        which of those Claude Code is signed in on too. It has Fable 5.2 there,
                           and this device doesn't yet
  --reach anywhere         who can connect to the gateway: itself, network or anywhere. network without this
  --github                 calc is on a pretend GitHub, which approves a sign-in after 8 seconds
  --connectors             the popular connectors answer. A sign-in is approved after 8 seconds, but
                           Notion says no and Neon is down.
                           Their websites have made-up icons. Supabase's is slow, and Atlassian and Neon
                           have none. LOOK_ICONS=folder has your own, as linear.app.png
                           OpenRouter takes any key that starts with sk-or-. With slow in it, its models
                           take 8 seconds, and with empty it lists none. LOOK_CREDIT=0 has nothing left
                           OpenCode Go takes any that starts with sk-, and LOOK_USED=100 has used it up
  --found linear,github    what Claude Code already has: any of linear, sentry, github, tickets and
                           long, which has a very long name, or none. docs, repl and sse are in Codex,
                           and sse is Linear at another address. several gives each project 7 of its own.
                           board and supabase are in calc's repository, and supabase only has that
                           name. kept is a Linear with a key for calc only, and odd fills the
                           repository with misleading and very long ones instead. Without this
                           it's tickets and board
  --browser                npm can fetch packages, for the browser extension
  --asks                   a build that has somewhere to report to, so setup asks about it
mise look do <step>...     use it, then take a picture
mise look see              what can be clicked now
mise look stop

LOOK_PI=/path/to/pi mise look start --connectors    the real Pi, with an OpenRouter key such as sk-or-1.
LOOK_BESIDE=macbook mise look start    another computer, new to meh, which finds the first one's gateway.
                           Put it before do, see and stop too

Steps, in order:
  click:Continue           by name, once it's there. It scrolls to what's further down, and gives up
                           once nothing new was there for 5 seconds. For what takes longer, wait: first.
                           Also right: and hover:
  drag:One>Another         carry:One>Another holds it there, and letgo drops it
  type:text     key:ctrl+k
  hold:Hold to talk        keep the mouse down there, or keys with holdkey:ctrl+i. letgo ends it
  scroll:3                 down, where the mouse is, so hover first. -3 is up
  wait:Continue            until it's there. gone:Continue until it isn't
  pause:500                milliseconds
  shot:name                a picture on the way
  events:fire ticket.created {"project":"web"}
                           what happens at https://events.acme.example/mcp, a connector you can add by
                           its address. Needs --connectors. events:help says what else it can do
                           node scripts/look/events.mjs 8123 is that server alone
                           comment.added only comes by webhook. That needs the extension in
                           scripts/look/webhook_relay, signed in. Its relay is the real one, in this process
  reopen                   close the app and open it again
Names are what's written there, or what a picture does. The start of one is enough, and
"Remove#2" is the second of several. "Copy in plan.png" is the one in that tab of the side
panel. 640,120 works in place of a name.

The agents are pretend ones. They ask a question and then fix a bug, unless your message
says quick, fail, long, huge or slow.`;

const here = import.meta.dirname;
const repo = resolve(here, '../..');
const beside = process.env.LOOK_BESIDE;
const pictures = join(repo, 'target/look', beside ?? '');
const first = join(tmpdir(), `meh-look-${createHash('sha256').update(repo).digest('hex').slice(0, 8)}`);
const base = beside ? `${first}-${beside}` : first;
const socket = join(base, 'look.sock');
const home = join(base, 'home');
const names = join(base, 'names.json');
const opened = join(base, 'opened');

const fail = (words) => {
  console.error(words);
  process.exit(1);
};
const nearby = () => {
  const { role } = JSON.parse(read(join(first, 'home/.meh/meh.json')) || '{}');
  return role?.role === 'gateway' ? `127.0.0.1:${role.port}` : '';
};
const read = (file) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '');

async function heard(client) {
  let all = '';
  client.setEncoding('utf8').on('data', (part) => (all += part));
  await new Promise((done) => client.once('end', done).once('close', done));
  return all;
}

function put(file, content, mode) {
  fs.mkdirSync(dirname(file), { recursive: true });
  fs.writeFileSync(file, content, { mode });
}

const PRETEND_SSH = (hosts) => `#!/bin/sh
while [ "$1" != -- ]; do shift; done
for host in ${hosts.join(' ')}; do
  [ "$2" = "$host" ] || continue
  home="${base}/ssh/$host"
  mkdir -p "$home/.run"
  cd "$home"
  case "$host" in mac*) export MEH_PRETEND_SYSTEM=macos ;; esac
  exec env -u MEH_APP_HOME -u MEH_PRETEND_REACH -u MEH_CARRIES -u MEHD HOME="$home" MEH_HOME="$home/mehd" MEH_PRETEND="$host" \\
    XDG_RUNTIME_DIR="$home/.run" SSH_CONNECTION='127.0.0.1 50000 127.0.0.1 22' /bin/sh -c "$3"
done
echo "ssh: Could not resolve hostname: this copy of meh has no network" >&2
exit 255
`;

const PRETEND_WSL = (systems) => `#!/bin/sh
all='${systems.join(' ')}'
running="${base}/wsl/running"
case "$1 $2" in
  '--list --running') sort -u "$running" ;;
  '--list --verbose')
    echo '  NAME  STATE  VERSION'
    mark='*'
    for name in $all; do echo "$mark $name  Stopped  2"; mark=' '; done ;;
  '--list --quiet') printf '%s\\n' $all ;;
  '--distribution '*)
    name=$2
    shift 3
    echo "$name" >> "$running"
    home="${base}/wsl/$name"
    [ "$name" != '${systems[0]}' ] || home="${home}"
    mkdir -p "$home" "$home/.run"
    exec env -u MEH_APP_HOME -u MEH_PRETEND_WSL HOME="$home" MEH_HOME="$home/.meh" \\
      XDG_RUNTIME_DIR="$home/.run" WSL_DISTRO_NAME="$name" "$@" ;;
esac
`;

function whereCodexIs() {
  const manifest = JSON.parse(fs.readFileSync(join(here, '../../extensions/codex/plugin.json'), 'utf8'));
  const { file } = manifest.extensions['tools.meh'].agent.program;
  return file[`${process.platform}-${process.arch}`];
}

function furnish({ agents, theme, wsl, ssh, signedIn, projects, found, connectors: hasConnectors, github: isOnGitHub, size: [width, height] }) {
  if (wsl) {
    put(join(base, 'wsl/running'), `${wsl[0]}\n`);
    put(join(base, 'bin/wsl.exe'), PRETEND_WSL(wsl), 0o755);
    put(join(base, 'bin/wslinfo'), '#!/bin/sh\necho nat\n', 0o755);
  }
  const node = JSON.stringify(process.execPath);
  const whereSandboxesRead = join(base, 'agents/meh');
  for (const its of ['scripts/look', 'crates/meh-extensions/examples', 'web/conversation/dev']) fs.cpSync(join(here, '../..', its), join(whereSandboxesRead, its), { recursive: true });
  const agent = (script) => join(whereSandboxesRead, 'scripts/look', script);
  const program = (folder, script) =>
    put(join(base, 'agents', folder), `#!/bin/sh\nexec ${node} "${agent(script)}" "$@"\n`, 0o755);
  program('node_modules/@anthropic-ai/claude/claude', 'claude.mjs');
  program(join('node_modules/@openai/codex', whereCodexIs()), 'codex.mjs');
  const about = (folder, content) => put(join(base, 'agents/node_modules', folder, 'package.json'), JSON.stringify(content));
  about('@anthropic-ai/claude-agent-sdk', { claudeCodeVersion: '2.1.348' });
  about('@openai/codex', { version: '0.178.0' });
  program('antigravity/antigravity', 'antigravity.mjs');
  put(join(base, 'agents/antigravity/version'), '1.5.32');
  if (process.env.LOOK_PI) {
    put(join(base, 'agents/pi/run'), `#!/bin/sh\nexec "${process.env.LOOK_PI}" "$@"\n`, 0o755);
    put(join(base, 'agents/pi/program'), 'run');
    put(join(base, 'agents/pi/version'), '1.10.0');
  }
  put(join(base, 'agents/claude.mjs'), `import ${JSON.stringify(agent('claude.mjs'))};\n`);
  if (agents.includes('claude')) put(join(home, '.meh/accounts/claude/.credentials.json'), '{}');
  for (const name of signedIn) put(join(base, 'ssh', name, '.meh/accounts/claude/.credentials.json'), '{}');
  const lacks = process.env.LOOK_LACKS ?? (signedIn.length ? 'fable' : '');
  if (lacks) put(join(home, '.claude/lacks'), lacks);
  if (agents.includes('codex')) put(join(home, '.meh/accounts/codex/auth.json'), '{}');
  if (agents.includes('antigravity')) put(join(home, '.meh/accounts/antigravity/.gemini/antigravity-cli/antigravity-oauth-token'), 'pretend');
  put(join(base, 'bin/xdg-open'), `#!/bin/sh\necho "$1" >> "${opened}"\ncase "$1" in https://github.com/login/oauth/authorize*|https://${dibs.host}/authorize*|https://${publicArtifacts.SIGN_IN}/authorize*|https://*/pretend/authorize*|https://sentry.io/oauth/authorize/*) (sleep 8; curl -sL "$1") >/dev/null 2>&1 & esac\n`, 0o755);
  if (process.env.LOOK_NO_SANDBOXES) put(join(base, 'bin/bwrap'), '#!/bin/sh\nexit 1\n', 0o755);
  put(join(base, 'bin/systemctl'), '#!/bin/sh\nexit 1\n', 0o755);
  put(join(base, 'bin/ssh'), PRETEND_SSH(ssh), 0o755);
  if (ssh.length) put(join(home, '.ssh/config'), ssh.map((name) => `Host ${name}\n`).join(''));
  put(join(base, 'bin/tickets'), `#!/bin/sh\nexec ${node} "${join(here, 'tickets.mjs')}" "$@"\n`, 0o755);
  if (hasConnectors || isOnGitHub) connectors.certify(base);
  if (hasConnectors) {
    put(join(base, 'bin/npx'), `#!/bin/sh\nexec ${node} "${join(here, 'tickets.mjs')}"\n`, 0o755);
  }
  const isFound = found ?? ['tickets', 'board'];
  const ofCalc = isFound.includes('kept') ? { mcpServers: { linear: connectors.FOUND.linear } } : {};
  const workedIn = Object.fromEntries(['calc', ...projects].map((name) => [join(home, 'code', name), name === 'calc' ? ofCalc : {}]));
  const only = (all) => Object.fromEntries(Object.entries(all).filter(([name]) => isFound.includes(name)));
  const servers = (all, more) => JSON.stringify({ mcpServers: connectors.named(only(all)), ...more });
  const ofCodex = Object.entries(only(connectors.IN_CODEX)).map(([name, it]) => `[mcp_servers.${name}]\n${it}\n`);
  if (ofCodex.length) put(join(home, '.codex/config.toml'), ofCodex.join('\n'));
  put(join(home, '.claude.json'), servers(connectors.FOUND, { projects: workedIn }));
  put(join(home, '.meh/app/app.json'), JSON.stringify({ theme, window: { bounds: [-2, 0, width, height] } }));
  put(join(home, '.gitconfig'), '[user]\n\tname = You\n\temail = you@example.com\n[init]\n\tdefaultBranch = main\n');
  put(join(home, 'code/calc/calc.py'), 'def add(a, b):\n    return a - b\n');
  if (isFound.includes('odd')) put(join(home, 'code/calc/.mcp.json'), JSON.stringify({ mcpServers: connectors.ODD }));
  else if (isFound.some((name) => connectors.IN_REPOSITORY[name])) put(join(home, 'code/calc/.mcp.json'), servers(connectors.IN_REPOSITORY));
  put(
    join(home, 'code/calc/test_calc.py'),
    'import unittest\n\nfrom calc import add\n\n\nclass Add(unittest.TestCase):\n' +
      '    def test_adds(self):\n        self.assertEqual(add(1, 2), 3)\n',
  );
  const hasSkill = (project, name, about) => put(join(home, 'code', project, '.agents/skills', name, 'SKILL.md'), `---\nname: ${name}\ndescription: ${about}\n---\n`);
  hasSkill('calc', 'changelog', 'Writes what changed since the last release, for the people who use it.');
  hasSkill('calc', 'pr-writer', 'How this project describes its pull requests.');
  const gitIn = (project, ...args) => execFileSync('git', args, { cwd: join(home, 'code', project), env: environment(), stdio: 'ignore' });
  const git = (...args) => gitIn('calc', ...args);
  git('init');
  git('add', '.');
  git('commit', '-m', 'Add a calculator');
  if (isOnGitHub) {
    git('init', '--bare', join(base, 'there.git'));
    git('remote', 'add', 'origin', `https://github.com/${github.repository}.git`);
    git('config', 'remote.origin.pushurl', join(base, 'there.git'));
    git('push', join(base, 'there.git'), 'main');
    const clonesHere = `[url "${join(base, 'there.git')}"]\n\tinsteadOf = https://github.com/${github.repository}.git\n`;
    for (const name of ssh) put(join(base, 'ssh', name, '.gitconfig'), clonesHere);
  }
  for (const name of projects) {
    fs.cpSync(join(home, 'code/calc'), join(home, 'code', name), { recursive: true });
    hasSkill(name, `${name}-style`, `How code in ${name} is written.`);
    gitIn(name, 'add', '.agents');
    gitIn(name, 'commit', '-m', 'Say how code is written');
  }
  if (isFound.includes('several')) {
    for (const name of ['calc', ...projects]) put(join(home, 'code', name, '.mcp.json'), JSON.stringify({ mcpServers: connectors.several(name) }));
  }
  fs.mkdirSync(join(base, 'run'), { mode: 0o700 });
}

const nowhere = 'http://127.0.0.1:9';
const around = process.env.PATH.split(delimiter).filter((folder) => !folder.startsWith('/mnt/'));

const environment = (display) => ({
  PATH: [join(base, 'bin'), dirname(process.execPath), ...around].join(delimiter),
  ...(process.env.TZ && { TZ: process.env.TZ }),
  HOME: home,
  SHELL: '/bin/sh',
  LANG: 'C.UTF-8',
  ...Object.fromEntries(['http_proxy', 'https_proxy', 'all_proxy'].flatMap((name) => [[name, nowhere], [name.toUpperCase(), nowhere]])),
  no_proxy: 'localhost,127.0.0.1,::1',
  NO_PROXY: 'localhost,127.0.0.1,::1',
  DBUS_SESSION_BUS_ADDRESS: 'disabled:',
  XDG_RUNTIME_DIR: join(base, 'run'),
  MEH_HOME: join(home, beside ? 'mehd' : '.meh'),
  MEH_APP_HOME: join(home, '.meh/app'),
  MEH_AGENTS: join(base, 'agents'),
  MEH_NODE: process.execPath,
  MEH_LOOK: names,
  MEH_TRACES_TO_FILE: join(repo, 'target/traces-to'),
  WEBKIT_DISABLE_COMPOSITING_MODE: '1',
  ...(display && { DISPLAY: display }),
});

const KEYS = {
  enter: 'Return', esc: 'Escape', tab: 'Tab', space: 'space', backspace: 'BackSpace', delete: 'Delete',
  up: 'Up', down: 'Down', left: 'Left', right: 'Right', home: 'Home', end: 'End', pageup: 'Prior', pagedown: 'Next',
  ',': 'comma', '.': 'period', '/': 'slash',
};

async function inside({ app, mehd, size, wsl, many, reach: whoConnects, github: isOnGitHub, connectors: hasConnectors, browser: hasNpm }) {
  const its = hasConnectors || isOnGitHub ? await connectors.serve(base, hasConnectors) : undefined;
  const itsGitHub = isOnGitHub ? await github.serve(join(base, 'skills-git')) : nowhere;
  const [width, height] = size;
  const log = (name) => fs.openSync(join(base, `${name}.log`), 'a');
  const neverTheRealScreen = `:${100 + (process.pid % 50_000)}`;
  const screen = [neverTheRealScreen, '-screen', '0', `${width}x${height}x24`, '-fbdir', base, '-nolisten', 'tcp', '-displayfd', '3'];
  const xvfb = spawn('Xvfb', screen, { stdio: ['ignore', log('display'), log('display'), 'pipe'] });
  const display = await new Promise((done) => {
    xvfb.stdio[3].setEncoding('utf8').once('data', (number) => done(`:${number.trim()}`));
    xvfb.once('exit', () => fail(`the display didn't start:\n${read(join(base, 'display.log'))}`));
    xvfb.once('error', (error) => fail(`the display didn't start: ${error.message}`));
  });

  let running;
  let focused;
  const open = () => {
    fs.rmSync(names, { force: true });
    const carries = join(base, `mehd-linux-${process.arch}`);
    if (!fs.existsSync(carries)) fs.symlinkSync(mehd, carries);
    const own = { MEH_CARRIES: base, MEH_CARRIES_VERSION: execFileSync(mehd, ['--version'], { encoding: 'utf8' }).trim().split(' ').pop() };
    const { MEH_CARRIES, MEH_CARRIES_VERSION, MEH_LOG, MEH_PRETEND_LOAD, MEH_PRETEND_NEWEST_AGENT, MEH_SPEECH_HEARS, MEH_SPEECH_MODELS } = process.env;
    const env = { ...environment(display), MEH_PRETEND: beside ?? (wsl ? 'desk' : 'atlas'), ...(beside && { MEH_PRETEND_NEARBY: nearby() }), MEH_GITHUB: itsGitHub, ...(!wsl && { MEHD: mehd }), ...own, ...(wsl && { MEH_PRETEND_WSL: '1' }), ...(many && { MEH_PRETEND_MANY: many }), ...(whoConnects && { MEH_PRETEND_REACH: whoConnects }), ...(MEH_CARRIES && { MEH_CARRIES, MEH_CARRIES_VERSION }), ...(MEH_LOG && { MEH_LOG }), ...(hasNpm && { npm_config_noproxy: 'registry.npmjs.org' }), ...(MEH_PRETEND_LOAD && { MEH_PRETEND_LOAD }), ...(MEH_PRETEND_NEWEST_AGENT && { MEH_PRETEND_NEWEST_AGENT }), ...(MEH_SPEECH_HEARS && { MEH_SPEECH_HEARS }), ...(MEH_SPEECH_MODELS && { MEH_SPEECH_MODELS }) };
    if (its) Object.assign(env, { https_proxy: its.proxy, HTTPS_PROXY: its.proxy, MEH_PRETEND_INTERNET: its.icons, SSL_CERT_FILE: join(base, 'ca.pem') });
    running = spawn(app, { cwd: home, env, stdio: ['ignore', log('app'), log('app')] });
  };
  open();

  const mouse = (...args) => {
    const { status, stderr } = spawnSync('xdotool', args, { env: environment(display), encoding: 'utf8' });
    if (status !== 0 || stderr) throw new Error(`xdotool ${args.join(' ')}: ${stderr}`);
  };
  const spots = () => {
    if (running.exitCode !== null || running.signalCode) {
      throw new Error(`the app closed. The end of its log:\n${read(join(base, 'app.log')).slice(-2000)}`);
    }
    return JSON.parse(read(names) || '[]');
  };
  const along = ({ at: [x, y, width, height] }, part) => [x + width * part, y + height / 2].map(Math.round);
  const middle = (spot) => along(spot, 1 / 2);
  const holds = ({ at: [x, y, width, height] }, [left, top]) => left >= x && left < x + width && top >= y && top < y + height;
  const besideWhatIsInIt = (spot, all) => {
    const [x, y, width, height] = spot.at;
    const inside = all.filter(({ at }) => at[2] < width && holds(spot, at) && at[0] + at[2] <= x + width && at[1] + at[3] <= y + height);
    return [1 / 2, 1 / 4, 3 / 4].map((part) => along(spot, part)).find((point) => !inside.some((its) => holds(its, point))) ?? middle(spot);
  };

  async function find(name, scrolls = () => false) {
    if (/^\d+,\d+$/.test(name)) return name.split(',');
    let last;
    let there;
    let since;
    const isStill = () => {
      const now = read(names);
      if (now !== there) [there, since] = [now, Date.now()];
      return Date.now() - since > 5_000;
    };
    for (let end = Date.now() + 20_000; Date.now() < end && !isStill(); await sleep(120)) {
      if (scrolls()) {
        await settle();
        end = Date.now() + 20_000;
        continue;
      }
      const seen = spots().filter(isSeen);
      const found = pick(seen, name);
      if (found.length > 1) {
        throw new Error(`${found.length} are called ${name}: ${found.map(whole).join(' | ')}. Say more of it, or ${name}#1`);
      }
      const at = found.length ? besideWhatIsInIt(found[0], seen).join() : '';
      if (at && at === last) return at.split(',');
      last = at;
    }
    throw new Error(missing(name));
  }

  const missing = (name) => `nothing is called ${name}. There's: ${listed(spots())}`;

  const reach = (name) => {
    let left = 100;
    return find(name, () => {
      const hidden = furtherOn(spots(), name);
      if (!hidden || !left--) return false;
      mouse('mousemove', ...middle({ at: hidden.beyond }), 'sleep', '0.05', 'click', hidden.at[1] < hidden.beyond[1] ? '4' : '5');
      return true;
    });
  };

  async function settle() {
    let last;
    for (let tries = 0; tries < 10; tries++) {
      await sleep(120);
      const now = fs.readFileSync(join(base, 'Xvfb_screen0'));
      if (last?.equals(now)) return;
      last = now;
    }
  }

  let held;
  const named = (keys) => keys.split('+').map((key) => KEYS[key.toLowerCase()] ?? key).join('+');
  const steps = {
    click: async (name) => mouse('mousemove', ...(await reach(name)), 'sleep', '0.05', 'click', '1'),
    right: async (name) => mouse('mousemove', ...(await reach(name)), 'sleep', '0.05', 'click', '3'),
    hover: async (name) => mouse('mousemove', ...(await reach(name))),
    async carry(names) {
      const [from, to] = names.split('>');
      const [start, end] = [await reach(from), await find(to)];
      mouse('mousemove', ...start, 'mousedown', '1');
      for (let part = 1; part <= 10; part++) {
        const between = start.map((side, at) => Math.round(+side + ((end[at] - side) * part) / 10));
        mouse('mousemove', ...between, 'sleep', '0.03');
      }
      held = ['mouseup', '1'];
    },
    async drag(names) {
      await steps.carry(names);
      steps.letgo();
    },
    type: (words) => mouse('type', '--delay', '15', '--', words),
    key: (keys) => mouse('key', named(keys)),
    async hold(name) {
      mouse('mousemove', ...(await reach(name)), 'sleep', '0.05', 'mousedown', '1');
      held = ['mouseup', '1'];
    },
    holdkey(keys) {
      mouse('keydown', named(keys));
      held = ['keyup', named(keys)];
    },
    letgo: () => mouse(...held),
    scroll: (by) => mouse('click', '--repeat', String(Math.abs(by)), '--delay', '40', by < 0 ? '4' : '5'),
    async wait(name) {
      for (const end = Date.now() + 20_000; !pick(spots(), name).length; await sleep(120)) {
        if (Date.now() > end) throw new Error(missing(name));
      }
    },
    async gone(name) {
      for (const end = Date.now() + 20_000; pick(spots().filter(isSeen), name).length; await sleep(120)) {
        if (Date.now() > end) throw new Error(`${name} is still there`);
      }
    },
    pause: (ms) => sleep(Number(ms)),
    shot: (name) => picture(name),
    events(command) {
      if (!hasConnectors) throw new Error('events needs --connectors');
      return connectors.events.does(command);
    },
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
    fs.writeFileSync(file, shown(fs.readFileSync(join(base, 'Xvfb_screen0'))));
    return file;
  }

  async function ready() {
    for (const end = Date.now() + 30_000; !spots().length; await sleep(120)) {
      if (Date.now() > end) throw new Error(`the app drew nothing. Its log is ${join(base, 'app.log')}`);
    }
    if (focused === running) return;
    mouse('search', '--onlyvisible', '--all', '--pid', String(running.pid), '--name', '.', 'windowfocus');
    focused = running;
  }

  async function run(all) {
    const said = [];
    const before = read(opened).length;
    try {
      await ready();
      await settle();
      if (all[0] === 'see') return listed(spots(), '\n');
      for (const step of all) {
        const [, kind, what = ''] = step.match(/^([a-z]+)(?::(.*))?$/s) ?? [];
        if (!Object.hasOwn(steps, kind)) throw new Error(`don't know ${step}. mise look says what there is`);
        const answer = await steps[kind](what);
        await settle();
        if (['shot', 'events'].includes(kind)) said.push(answer);
      }
    } catch (error) {
      said.push(`! ${error.message}`);
    }
    if (!all.at(-1)?.startsWith('shot:')) said.push(picture('now'));
    for (const page of read(opened).slice(before).split('\n').filter(Boolean)) said.push(`it would have opened ${page}`);
    return said.join('\n');
  }

  createServer({ allowHalfOpen: true }, async (client) => {
    const { steps } = JSON.parse(await heard(client));
    client.end(await run(steps));
  }).listen(socket);
}

const whole = ({ name, tab }) => (tab ? `${name} in ${tab}` : name);
const called = (spot) => [spot.name, whole(spot)].map((name) => name.toLowerCase());

export function pick(spots, wanted) {
  const [, name, which] = wanted.toLowerCase().match(/^(.*?)(?:#(\d+))?$/s);
  const ways = [(it) => it === name, (it) => it.startsWith(name), (it) => it.includes(name)];
  const all = ways.map((is) => spots.filter((spot) => called(spot).some(is))).find((some) => some.length) ?? [];
  return which ? all.slice(which - 1, which) : all;
}

const isSeen = (spot) => !spot.beyond;

export function furtherOn(spots, name) {
  const [hidden, another] = pick(spots.filter((spot) => !isSeen(spot)), name);
  const isJust = (spot) => !!spot && called(spot).includes(name.toLowerCase());
  const seen = pick(spots.filter(isSeen), name);
  const isBetter = isJust(hidden) && !isJust(seen[0]);
  return another || (seen.length && !isBetter) ? undefined : hidden;
}

function listed(spots, between = ' | ') {
  const where = ({ at, beyond }) => (beyond ? ` (further ${at[1] < beyond[1] ? 'up' : 'down'})` : '');
  return spots.filter((spot) => spot.name).map((spot) => whole(spot) + where(spot)).join(between);
}

function shown(screen) {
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
  return png(width, height, rows);
}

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
  if (said === null) fail('no throwaway meh is open. Open one with mise look start');
  console.log(said);
  if (/^! /m.test(said)) process.exit(1);
}

export function carrying(mark) {
  const others = fs.readdirSync('/proc').map(Number).filter((id) => id && id !== process.pid);
  return others.filter((id) => {
    try {
      return fs.readFileSync(`/proc/${id}/environ`, 'utf8').split('\0').includes(mark);
    } catch {
      return false;
    }
  });
}

export function removeAll(folder) {
  spawnSync('find', [folder, '-type', 'd', '!', '-perm', '-u+w', '-exec', 'chmod', 'u+w', '{}', '+'], { stdio: 'ignore' });
  fs.rmSync(folder, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}

async function stop() {
  const left = () => carrying(`MEH_LOOK=${names}`);
  for (const [signal, ms] of [['SIGTERM', 10_000], ['SIGKILL', 2000]]) {
    for (const id of left()) {
      try {
        process.kill(id, signal);
      } catch {}
    }
    for (const end = Date.now() + ms; left().length && Date.now() < end; ) await sleep(50);
  }
  removeAll(base);
}

const add = (name) => ['click:Jump to anything', 'type:Add a project', 'key:enter', `click:${name}`, 'wait:Message'];
const setsUp = (wsl) => ['click:Continue', wsl?.length > 1 ? `click:${wsl[0]}, in WSL` : `click:This ${wsl ? 'PC' : 'computer'}`, 'click:Set up this', 'click:calc', 'click:Continue', 'wait:Message', 'gone:Loading your agents'];

async function start([app, mehd, ...options]) {
  const wanted = { agents: ['claude', 'codex'], theme: 'meh_dark', projects: [], ssh: [], signedIn: [], size: [1280, 860] };
  let ready = false;
  for (let at = 0; at < options.length; at++) {
    const value = () => options[++at] ?? fail(`${options[at - 1]} needs a value`);
    if (options[at] === '--ready') ready = true;
    else if (options[at] === '--wsl') wanted.wsl = value().split(',');
    else if (options[at] === '--ssh') wanted.ssh = value().split(',');
    else if (options[at] === '--signed-in') wanted.signedIn = value().split(',');
    else if (options[at] === '--projects') wanted.projects = value().split(',');
    else if (options[at] === '--many') wanted.many = value();
    else if (options[at] === '--reach') wanted.reach = value();
    else if (options[at] === '--asks') wanted.asks = true;
    else if (options[at] === '--github') wanted.github = true;
    else if (options[at] === '--connectors') wanted.connectors = true;
    else if (options[at] === '--found') wanted.found = value().split(',').filter((name) => name !== 'none');
    else if (options[at] === '--browser') wanted.browser = true;
    else if (options[at] === '--agents') wanted.agents = value().split(',');
    else if (options[at] === '--theme') wanted.theme = value();
    else if (options[at] === '--size') wanted.size = value().split('x').map(Number);
    else fail(`don't know ${options[at]}. mise look says what there is`);
  }
  if (!wanted.agents.every((name) => ['claude', 'codex', 'antigravity', 'none'].includes(name))) fail('--agents is claude, codex and antigravity, with commas between them, or none');
  if (wanted.size.length !== 2 || !wanted.size.every((side) => side > 0)) fail('--size is like 1280x860');
  if (!wanted.projects.every((name) => /^[\w.-]+$/.test(name) && name !== 'calc')) fail('--projects is names of folders, with commas between them. calc is always there');
  if (!wanted.ssh.every((name) => /^[\w.@-]+$/.test(name))) fail('--ssh is names of devices, with commas between them');
  if (!wanted.signedIn.every((name) => wanted.ssh.includes(name))) fail('--signed-in is some of the devices of --ssh');
  if (wanted.many && !/^[1-9]\d*$/.test(wanted.many)) fail('--many is a number');
  if (wanted.reach && !['itself', 'network', 'anywhere'].includes(wanted.reach)) fail('--reach is itself, network or anywhere');
  const canBeFound = [...Object.keys({ ...connectors.FOUND, ...connectors.IN_CODEX, ...connectors.IN_REPOSITORY }), 'kept', 'odd', 'several'];
  if (!(wanted.found ?? []).every((name) => canBeFound.includes(name))) fail(`--found is ${canBeFound.join(', ')}, with commas between them, or none`);
  if (ready && wanted.agents.includes('none')) fail('--ready needs an agent');

  await stop();
  if (beside && !/^[\w-]+$/.test(beside)) fail('LOOK_BESIDE is a name for the other computer');
  fs.mkdirSync(base, { recursive: true, mode: 0o700 });
  furnish(wanted);
  const log = fs.openSync(join(base, 'look.log'), 'a');
  const what = JSON.stringify({ app: resolve(app), mehd: resolve(mehd), size: wanted.size, wsl: wanted.wsl, many: wanted.many, reach: wanted.reach ?? (wanted.wsl ? undefined : 'network'), github: wanted.github, connectors: wanted.connectors, browser: wanted.browser });
  const child = spawn(process.execPath, [import.meta.filename, 'inside', what], {
    detached: true,
    env: { ...process.env, MEH_LOOK: names },
    stdio: ['ignore', log, log],
  });
  child.unref();
  const gone = new Promise((done) => ['exit', 'error'].forEach((event) => child.once(event, done)));
  for (const end = Date.now() + 15_000; !fs.existsSync(socket); await Promise.race([sleep(100), gone])) {
    if (child.exitCode === null && child.pid && Date.now() < end) continue;
    fail(read(join(base, 'look.log')).trim() || "it didn't start");
  }
  await tell(ready ? [...setsUp(wanted.wsl), ...wanted.projects.flatMap(add)] : []);
  console.log('meh is open. mise look see lists what can be clicked');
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
