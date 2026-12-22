import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { Guests } from './guests.mjs';
import { Home, INSTALL, REFUSED, WALLPAPER, installsByCommand, isSo, rebooted, refusesAWrongSignature, runs, setsUpByItself, showsAThread, theAppUpdates, theGatewayUpdates } from './home.mjs';

const here = import.meta.dirname;
const root = resolve(here, '../..');
const ON_SCREEN = 'export $(systemctl --user show-environment | grep -E "^(DISPLAY|WAYLAND_DISPLAY|XAUTHORITY|DBUS_SESSION_BUS_ADDRESS)=") GDK_BACKEND=x11';

const tar = (...args) => execFileSync('tar', ['-cf', '-', ...args], { maxBuffer: 1 << 29 });

class Linux extends Home {
  constructor({ releases, offered, client, ...given }) {
    super({ ...given, project: '/home/someone/calc', itself: 'device', guests: new Guests(`meh-verify-${process.pid}-${given.name}`, releases, offered) });
    this.client = client;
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

  screen(guest, ...steps) {
    const seconds = 90 + steps.reduce((sum, step) => sum + Number(step.match(/^within:(\d+)$/)?.[1] ?? 0), 0);
    const words = steps.map((step) => `'${step.replaceAll("'", `'\\''`)}'`).join(' ');
    return this.guests.run(guest, `${ON_SCREEN}; python3 ~/screen.py ${words}`, { seconds });
  }

  open(guest) {
    this.screen(guest, 'see');
    this.guests.run(guest, 'systemd-run --user --collect --quiet -p KillMode=process gtk-launch meh');
  }

  async reboot(guest) {
    const before = this.guests.run(guest, 'cat /proc/sys/kernel/random/boot_id');
    this.guests.try(guest, 'sudo systemctl reboot --no-block');
    await this.guests.until(guest, `[ "$(cat /proc/sys/kernel/random/boot_id)" != ${before} ] && pgrep -x gnome-shell`, 'the reboot', 90);
  }
}

const isolated = (home, guest) => home.check(`${guest} reaches the release server, and nothing else`, () => {
  home.run(guest, 'curl -fsS -m 5 -o /dev/null https://meh.tools/install');
  const tries = [['curl -sS -m 3 https://1.1.1.1', REFUSED], ['curl -sS -m 3 http://10.1.1.2:7433', REFUSED], ['getent hosts github.com', [2]]];
  for (const [script, expected] of tries) {
    const { code, said } = home.guests.try(guest, script);
    isSo(expected.includes(code), `${script} ended with ${code}: ${said}`);
  }
  isSo(home.guests.inside('ls', '/sys/class/net').trim() === 'lo', 'its container has a network');
});

export async function command(given) {
  const home = new Linux({ ...given, name: 'command' });
  const { release } = given;
  const { check } = home;
  try {
    await home.add('desk');
    await isolated(home, 'desk');
    await installsByCommand(home, release, 'mehd-linux-x64');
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
  await setsUpByItself(home, release);
  threads = [await showsAThread(home)];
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
  const home = new Linux({ ...given, name: 'app' });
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
  const home = new Linux({ ...given, name: 'update', offered: previous.version });
  const { check } = home;
  try {
    const threads = await household(home, previous);
    await refusesAWrongSignature(home, release, previous);
    await theGatewayUpdates(home, release, ['atlas']);
    await theAppUpdates(home, release);
    await check('Threads from before go on, on both devices', async () => {
      for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
    });
    await rebooted(home, ['desk', 'atlas'], release, threads);
  } finally {
    home.end();
  }
}
