import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { Guests } from './guests.mjs';

const here = import.meta.dirname;
const root = resolve(here, '../..');
const WALLPAPER = 'ff00ff';
const COLOURS_IN_TEXT = 8;
const PATHS = 'export PATH=$HOME/.local/bin:$PATH';
const ON_SCREEN = 'export $(systemctl --user show-environment | grep -E "^(DISPLAY|WAYLAND_DISPLAY|XAUTHORITY|DBUS_SESSION_BUS_ADDRESS)=") GDK_BACKEND=x11';
const INSTALL = 'curl -fsSL https://meh.tools/install | sh';

const isSo = (claim, otherwise) => {
  if (!claim) throw new Error(otherwise);
};

const tar = (...args) => execFileSync('tar', ['-cf', '-', ...args], { maxBuffer: 1 << 29 });

class Home {
  constructor({ name, releases, offered, client, pictures, check }) {
    Object.assign(this, { name, pictures, client, guests: new Guests(`meh-verify-${process.pid}-${name}`, releases, offered) });
    this.check = (what, does) => check(what, async () => {
      try {
        await does();
      } catch (error) {
        for (const guest of this.guests.ports.keys()) this.picture(guest, `failed-${guest}`);
        throw error;
      }
    });
  }

  async add(guest) {
    this.guests.boot(guest);
    await this.guests.until(guest, 'pgrep -x gnome-shell', 'its desktop', 90);
    const certificate = this.guests.inside('cat', '/tmp/state/ca.pem');
    this.guests.run(guest, `sudo hostnamectl set-hostname ${guest} && sudo tee /usr/local/share/ca-certificates/verify.crt > /dev/null &&
      sudo update-ca-certificates > /dev/null 2>&1 && echo "10.1.1.2 meh.tools
127.0.1.1 ${guest}" | sudo tee -a /etc/hosts > /dev/null
      for key in picture-uri picture-uri-dark; do gsettings set org.gnome.desktop.background $key ''; done
      gsettings set org.gnome.desktop.background primary-color '#${WALLPAPER}'; gsettings set org.gnome.desktop.background color-shading-type solid`, { input: certificate });
    this.guests.run(guest, 'cat > ~/pretend-agent.sh', { input: readFileSync(join(here, 'pretend-agent.sh')) });
    this.guests.run(guest, 'cat > ~/screen.py', { input: readFileSync(join(here, 'screen.py')) });
    this.guests.run(guest, 'sh ~/pretend-agent.sh', { input: tar('-C', root, 'scripts/look', 'crates/meh-extensions/examples') });
    this.guests.run(guest, 'mkdir -p ~/.local/bin && tar -xf - -C ~/.local/bin', { input: tar('-C', this.client, 'meh-verify') });
  }

  run(guest, script, options) {
    return this.guests.run(guest, `${PATHS}; ${script}`, options);
  }

  screen(guest, ...steps) {
    const seconds = 90 + steps.reduce((sum, step) => sum + Number(step.match(/^within:(\d+)$/)?.[1] ?? 0), 0);
    const words = steps.map((step) => `'${step.replaceAll("'", `'\\''`)}'`).join(' ');
    return this.guests.run(guest, `${ON_SCREEN}; python3 ~/screen.py ${words}`, { seconds });
  }

  open(guest) {
    this.screen(guest, 'see');
    this.guests.run(guest, 'systemd-run --user --collect --quiet -p KillMode=process gtk-launch meh');
  }

  picture(guest, name) {
    this.guests.shot(guest, join(this.pictures, `${this.name}-${name}.png`));
  }

  where(guest, name) {
    return this.screen(guest, `where:${name}`).split(' ').map(Number);
  }

  async isDrawn(guest, name, place = this.where(guest, name)) {
    const end = Date.now() + 10_000;
    for (;;) {
      const colours = this.guests.colours(guest, place);
      if (!colours.has(WALLPAPER) && colours.size >= COLOURS_IN_TEXT) return;
      isSo(Date.now() < end, `${name} isn't drawn: ${colours.size} colours${colours.has(WALLPAPER) ? ', and one is the wallpaper' : ''}`);
      await sleep(500);
    }
  }

  pair(guest) {
    this.run(guest, 'link=$(meh setup code | grep -o "https://[^ ]*") && meh-verify ~/client pair "$link"');
  }

  index(guest) {
    return JSON.parse(this.run(guest, 'meh-verify ~/client index'));
  }

  async becomes(guest, what, is, seconds = 60) {
    const end = Date.now() + seconds * 1000;
    let last;
    while (Date.now() < end) {
      try {
        const index = this.index(guest);
        const its = is(index);
        if (its) return its;
        last = JSON.stringify(devicesIn(index));
      } catch (error) {
        last = error.message;
      }
      await sleep(1000);
    }
    throw new Error(`${what} within ${seconds} seconds. Last seen: ${last}`);
  }

  async finishes(guest, thread, after = 0) {
    const events = await this.becomes(guest, "the thread's turn didn't end", () => {
      const all = JSON.parse(this.run(guest, `meh-verify ~/client events ${thread} ${after}`));
      return all.some(({ kind }) => kind === 'turn_finished') && all;
    });
    const { outcome, error } = events.find(({ kind }) => kind === 'turn_finished');
    isSo(outcome === 'finished', `its turn ${outcome}: ${error ?? ''}`);
    const said = events.filter(({ kind }) => kind === 'agent_message').flatMap(({ content }) => content);
    isSo(said.some(({ text }) => text?.trim()), 'the agent said nothing');
  }

  async start(guest, device) {
    await this.becomes(guest, `no agent is signed in on ${device}`, (index) =>
      !Object.keys(index.state.profiles).length || devicesIn(index).find(({ name }) => name === device)?.profiles.length);
    return this.run(guest, `meh-verify ~/client start ${device} /home/someone/calc 'quick: explain what calc.py does'`);
  }

  async answers(guest, thread, words) {
    const { seq } = this.index(guest).threads[thread].summary;
    this.run(guest, `meh-verify ~/client say ${thread} '${words}'`);
    return this.finishes(guest, thread, seq);
  }

  async reboot(guest) {
    const before = this.guests.run(guest, 'cat /proc/sys/kernel/random/boot_id');
    this.guests.try(guest, 'sudo systemctl reboot --no-block');
    await this.guests.until(guest, `[ "$(cat /proc/sys/kernel/random/boot_id)" != ${before} ] && pgrep -x gnome-shell`, 'the reboot', 90);
  }

  end() {
    this.guests.end();
  }
}

const devicesIn = (index) => Object.entries(index.workers).map(([id, worker]) => ({
  name: index.state.devices[id]?.name,
  online: worker.online,
  release: worker.release,
  sum: worker.build?.sum,
  takesAny: worker.build?.takes_any,
  isProving: worker.is_proving,
  profiles: worker.profiles,
}));

const runs = (index, name, { version, mehd }) => {
  const its = devicesIn(index).find((device) => device.name === name);
  return its?.online && its.release === version && its.sum === mehd && !its.isProving && its.takesAny === false && its;
};

const REFUSED = [6, 7, 28];
const isolated = (home, guest) => home.check(`${guest} reaches the release server, and nothing else`, () => {
  home.run(guest, 'curl -fsS -m 5 -o /dev/null https://meh.tools/install');
  const tries = [['curl -sS -m 3 https://1.1.1.1', REFUSED], ['curl -sS -m 3 http://10.1.1.2:7433', REFUSED], ['getent hosts github.com', [2]]];
  for (const [script, expected] of tries) {
    const { code, said } = home.guests.try(guest, script);
    isSo(expected.includes(code), `${script} ended with ${code}: ${said}`);
  }
  isSo(home.guests.inside('ls', '/sys/class/net').trim() === 'lo', 'its container has a network');
});

const rebooted = (home, guests, release, threads) => home.check('After a reboot they run by themselves, and the threads go on', async () => {
  await Promise.all(guests.map((guest) => home.reboot(guest)));
  for (const guest of guests) await home.becomes('desk', `${guest} didn't come back`, (index) => runs(index, guest, release), 90);
  for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
});

export async function command(given) {
  const home = new Home({ ...given, name: 'command' });
  const { release } = given;
  const { check } = home;
  try {
    await home.add('desk');
    await isolated(home, 'desk');
    await check('The install command refuses a damaged download', () => {
      home.guests.internet('damaged', 'mehd-linux-x64');
      const { ok, said } = home.guests.try('desk', INSTALL);
      home.guests.internet('damaged', '');
      isSo(!ok && said.includes('the download is damaged'), `it said: ${said}`);
      isSo(!home.guests.try('desk', 'test -e ~/.local/bin/mehd').ok, 'it installed it anyway');
    });
    await check('The install command installs mehd', () => {
      home.run('desk', INSTALL);
      const has = home.run('desk', 'sha256sum ~/.local/bin/mehd | cut -d " " -f 1');
      isSo(has === release.mehd, `it installed another file: ${has}`);
      isSo(home.run('desk', 'meh --version') === `meh ${release.version}`, 'meh --version says another version');
    });
    let thread;
    await check('mehd sets up a gateway that runs a thread', async () => {
      home.run('desk', 'meh setup gateway');
      home.pair('desk');
      thread = await home.start('desk', 'desk');
      await home.finishes('desk', thread);
    });
    await check("It's the release's mehd, and takes only signed releases", () =>
      home.becomes('desk', "it isn't", (index) => runs(index, 'desk', release)));
    await rebooted(home, ['desk'], release, [thread]);
    for (const system of ['oldest', 'debian', 'fedora', 'alpine']) {
      const name = { oldest: 'Ubuntu 22.04' }[system] ?? system[0].toUpperCase() + system.slice(1);
      const inside = (what) => `docker run --rm --add-host meh.tools:10.1.1.2 --user 1000 --env HOME=/tmp --env CURL_CA_BUNDLE=/ca.crt --volume /etc/ssl/certs/ca-certificates.crt:/ca.crt:ro ${system} sh -euc '${what}'`;
      await check(`The install command works twice on ${name}, and its mehd starts`, () => {
        const said = home.run('desk', inside(`${INSTALL}; ${INSTALL}; /tmp/.local/bin/meh --version`));
        isSo(said.endsWith(`meh ${release.version}`), `it said: ${said}`);
      });
      if (system !== 'oldest') continue;
      await check(`The app starts on ${name}, with every library it needs`, () => {
        const said = home.run('desk', inside(`${INSTALL} -s -- --app; cd $HOME/.local/lib/meh; ldd meh-app speech/meh-speech 2>&1; ./meh-app --version`));
        isSo(said.includes('Open meh from your applications') && !said.includes('not found') && !said.includes("can't open until") && said.endsWith(`meh ${release.version}`), `it said: ${said}`);
      });
    }
  } finally {
    home.end();
  }
}

const reopen = async (home, guest) => {
  home.guests.try(guest, 'pkill -x meh-app');
  await home.guests.until(guest, '! pgrep -x meh-app', 'closing the app', 20);
  home.open(guest);
};

const showsApp = ({ apps }, { version }) => Object.values(apps).some((its) => its.online && its.release === version);

async function household(home, release) {
  const { check } = home;
  let threads;
  await Promise.all([home.add('desk'), home.add('atlas')]);
  await isolated(home, 'desk');
  await isolated(home, 'atlas');
  await check('The install command installs the app, and its icon opens it', async () => {
    const said = home.run('desk', `${INSTALL} -s -- --app`);
    isSo(said.includes('Open meh from your applications'), `it said: ${said}`);
    home.open('desk');
    home.screen('desk', 'wait:Continue');
    await home.isDrawn('desk', 'Continue');
    home.picture('desk', '1-welcome');
  });
  await check('The app sets this computer up with the mehd it carries', async () => {
    isSo(!home.guests.try('desk', 'test -e ~/.local/bin/mehd').ok, 'there was a mehd before');
    home.screen('desk', 'click:Continue', 'click:No, set up this device', 'wait:Set up this device');
    home.picture('desk', '2-where');
    home.screen('desk', 'click:Set up this device', "wait:I'll do this later");
    home.picture('desk', '3-project');
    home.screen('desk', "click:I'll do this later", 'wait:Settings');
    home.pair('desk');
    await home.becomes('desk', "it doesn't run the release's mehd", (index) => runs(index, 'desk', release));
    await home.becomes('desk', "the app doesn't say it's this release", (index) => showsApp(index, release));
  });
  await check('A thread shows in the app, and is drawn', async () => {
    const thread = await home.start('desk', 'desk');
    await home.finishes('desk', thread);
    home.screen('desk', 'click:Quick', 'wait:Copy message');
    const [left, bottom, width] = home.where('desk', 'Message');
    const [, header, , tall] = home.where('desk', 'Show the side panel');
    const top = header + tall + 20;
    await home.isDrawn('desk', 'the conversation', [left, top, width, bottom - 40 - top]);
    await home.isDrawn('desk', 'Settings');
    home.picture('desk', '4-thread');
    threads = [thread];
  });
  await check('The app adds a second device, without the internet', async () => {
    home.guests.internet('down', 'yes');
    const command = home.screen('desk', 'click:Settings', 'click:Devices', 'click:Add device', 'click:Server', 'click:Use a command instead', 'click:Copy', 'copied');
    home.run('atlas', `set -o pipefail; ${command}`);
    await home.becomes('desk', "atlas didn't join with the mehd that the app carries", (index) => runs(index, 'atlas', release));
    home.guests.internet('down', '');
    home.screen('desk', 'wait:atlas');
    home.picture('desk', '5-devices');
    const thread = await home.start('desk', 'atlas');
    await home.finishes('desk', thread);
    threads.push(thread);
  });
  return threads;
}

export async function app(given) {
  const home = new Home({ ...given, name: 'app' });
  try {
    const threads = await household(home, given.release);
    await rebooted(home, ['desk', 'atlas'], given.release, threads);
  } finally {
    home.end();
  }
}

export async function update(given) {
  const { release, previous } = given;
  if (!previous) return given.skip('Updates from the last release', "there's no release before this one");
  const home = new Home({ ...given, name: 'update', offered: previous.version });
  const { check, guests } = home;
  try {
    const threads = await household(home, previous);
    await check('A release with a wrong signature is refused, and the old one runs on', async () => {
      guests.internet('damaged', 'release.txt.sig');
      guests.internet('offered', release.version);
      guests.try('desk', `${PATHS}; meh update`);
      await home.becomes('desk', "it didn't say why it refuses it", ({ work }) => work['builds/']?.trouble?.includes("isn't signed with a key of meh's"));
      const taken = guests.asked().filter(({ path }) => path.startsWith(`/releases/${release.version}/mehd-`));
      isSo(!taken.length, `it fetched ${taken.map(({ path }) => path).join(', ')} anyway`);
      for (const guest of ['desk', 'atlas']) isSo(runs(home.index('desk'), guest, previous), `${guest} runs something else`);
      guests.internet('damaged', '');
    });
    await check('The gateway updates and passes its trial, and only then the other device does', async () => {
      home.run('desk', 'meh update');
      let [passed, tooEarly] = [false, false];
      await home.becomes('desk', "they didn't both update", (index) => {
        passed ||= Boolean(runs(index, 'desk', release));
        tooEarly ||= !passed && devicesIn(index).some(({ name, release: its }) => name === 'atlas' && its === release.version);
        return passed && runs(index, 'atlas', release);
      }, 200);
      isSo(!tooEarly, "the other device updated before the gateway's trial was over");
    });
    await check('The app updates itself and opens again', async () => {
      await reopen(home, 'desk');
      home.screen('desk', 'click:Settings', 'click:Devices', 'within:90', 'wait:Restart to update');
      home.picture('desk', '6-update');
      const before = guests.run('desk', 'pgrep -x meh-app');
      home.screen('desk', 'click:Restart to update');
      await guests.until('desk', `pid=$(pgrep -x meh-app) && [ "$pid" != ${before} ]`, 'opening again', 40);
      home.screen('desk', 'wait:Settings');
      await home.isDrawn('desk', 'Settings');
      home.picture('desk', '7-updated');
      await home.becomes('desk', "the app isn't the new one", (index) => showsApp(index, release));
    });
    await check('Threads from before go on, on both devices', async () => {
      for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
    });
    await rebooted(home, ['desk', 'atlas'], release, threads);
  } finally {
    home.end();
  }
}
