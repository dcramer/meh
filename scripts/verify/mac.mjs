import { readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { pretendAgent } from './agent.mjs';
import { quoted } from './guests.mjs';
import {
  Home, INSTALL, REFUSED, darkZone, installsByCommand, isSo, rebooted, refusesAWrongSignature, runs, setsUpByItself, showsAThread, theAppUpdates, theGatewayUpdates,
} from './home.mjs';
import { Macs } from './macs.mjs';
import { ALONE, sumOf } from './record.mjs';
import { REPORTS_GO_TO, ThisMac } from './this-mac.mjs';

const here = import.meta.dirname;
const root = resolve(here, '../..');
const SECONDS_TO_FORGET_AN_APP = 5;
const SECONDS_TO_SET_UP = { arm64: 30, x64: 120 };
const SECONDS_TO_SAMPLE = 3;
const WATCHES_THE_SETUP = `while :; do date +%T; ps -Ao pid,pcpu,time,args | grep -E 'mehd|/meh |^ *[0-9]+ .*meh |oahd|meh-app' | grep -v grep; sleep 1; done`;
const [NO_ROUTE, NO_NAME] = [REFUSED, [6]];
const HAS_AGENTS = 'launchctl setenv MEH_AGENTS ~/agents; launchctl setenv MEH_NODE /opt/node/bin/node';
const FROM_A_BROWSER = `"0083;$(printf %x $(date +%s));Safari;$(uuidgen)"`;
const NOTARIZED = 'source=Notarized Developer ID';
const SERVICE = 'gui/$(id -u)/tools.meh.mehd';
const ASKS_FOR_THE_SYSTEM = ['UserNotificationCenter', 'CoreServicesUIAgent', 'SecurityAgent'];
const BAD = `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>bad</string><key>CFBundleIdentifier</key><string>tools.meh.bad</string><key>CFBundleName</key><string>Bad</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>`;
const SECONDS_TO_COPY = 60;
const copyWithFinder = (seconds) => `osascript -e 'with timeout of ${seconds} seconds' -e 'tell application "Finder" to duplicate (POSIX file "/Volumes/meh/meh.app" as alias) to (POSIX file "/Applications" as alias)' -e 'end timeout'`;
const [MENU_BAR, DOCK] = [30, 70];
const SECONDS_TO_LOOK = 30;
const betweenMenuBarAndDock = ({ width, height, density }) => [0, MENU_BAR * density, width, height - (MENU_BAR + DOCK) * density];

const mehdOf = (release, chip) => ({ ...release, mehd: sumOf(join(release.folder, `mehd-darwin-${chip}`)) });

class Mac extends Home {
  constructor({ name, release, releases, offered, client, pictures, check, drew, took, skip, isHere, chip = 'arm64' }) {
    const guests = isHere ? new ThisMac() : new Macs(name);
    super({ name, release, pictures, check, drew, project: `${guests.home}/calc`, itself: 'Mac', guests });
    Object.assign(this, { releases, offered, client, took, skip, isHere, chip, disk: `meh-mac-${chip}.dmg` });
  }

  async add(guest, offered) {
    const { guests } = this;
    await guests.boot(guest);
    Object.assign(this, { stillPart: betweenMenuBarAndDock(guests.looks), density: guests.looks.density });
    const [size, needed] = [guests.screen(guest), guests.looks].map(({ width, height }) => `${width}x${height}`);
    isSo(size === needed, `the screen of ${guest} is ${size}, and the checks need ${needed}`);
    this.isDark(guest, Number(guests.run(guest, `sudo ln -sf /usr/share/zoneinfo/${darkZone().unix} /etc/localtime && date +%H`)));
    guests.run(guest, `mkdir -p ~/releases/${offered} && echo nothing yet > ~/releases/${offered}/install`);
    await guests.serve(guest, offered);
    const { sets, brings } = pretendAgent();
    guests.run(guest, 'cat > ~/pretend-agent.sh', { input: sets });
    guests.run(guest, '/bin/sh ~/pretend-agent.sh', { input: brings });
    guests.run(guest, HAS_AGENTS);
    await guests.send(guest, this.client, ['meh-verify'], `${guests.home}/.local/bin`);
  }

  async gets(guest, { name, isNightly }, files) {
    const names = ['release.txt', 'release.txt.sig', 'notice', ...(isNightly ? [] : ['install']), ...files];
    await this.guests.send(guest, join(this.releases, name), names, `${this.guests.home}/releases/${name}`);
  }

  screen(guest, ...steps) {
    const { patience } = this.guests;
    const limited = [`within:${SECONDS_TO_LOOK}`, ...steps];
    const limits = limited.map((step) => step.replace(/^within:(\d+)$/, (_, seconds) => `within:${seconds * patience}`));
    const seconds = 60 + limited.reduce((sum, step) => sum + Number(step.match(/^within:(\d+)$/)?.[1] ?? 0), 0);
    return this.guests.run(guest, `~/screen ${limits.map(quoted).join(' ')}`, { seconds });
  }

  dialog(guest, ...steps) {
    return this.screen(guest, 'in:CoreServicesUIAgent', ...steps);
  }

  get seesGatekeeperAsk() {
    return !(this.isHere && this.chip === 'x64');
  }

  whatTheSystemAsks(guest) {
    return this.guests.run(guest, `for one in ${ASKS_FOR_THE_SYSTEM.join(' ')}; do ~/screen in:$one see || exit; done`);
  }

  hasAppleSignatures(guest, { name }, app) {
    const from = `${this.guests.home}/releases/${name}`;
    this.guests.run(guest, 'cat > ~/mac-verify.sh', { input: readFileSync(join(root, 'scripts/mac-verify.sh')) });
    this.isNotarized(guest, `${from}/${this.disk}`, 'open --context context:primary-signature');
    const its = `${from}/mehd-darwin-${this.chip}`;
    this.guests.run(guest, `codesign --verify --strict ${from}/${this.disk} && sh ~/mac-verify.sh --binary tools.meh.mehd ${its} && sh ~/mac-verify.sh --app ${app} ${its}`);
    const teams = [`${from}/${this.disk}`, its, app].map((one) => this.teamOf(guest, one));
    isSo(new Set(teams).size === 1, `other Apple teams signed the disk image, mehd and the app: ${teams.join(', ')}`);
    return teams[0];
  }

  teamOf(guest, path) {
    const team = this.guests.try(guest, `codesign --display --verbose=2 ${path}`).said.match(/^TeamIdentifier=(\w{10})$/m)?.[1];
    isSo(team, `${path} says no Apple team`);
    return team;
  }

  isRunning(guest) {
    return this.guests.run(guest, 'pgrep -x meh-app || [ $? = 1 ]') !== '';
  }

  isNotarized(guest, path, type) {
    const { ok, said } = this.guests.try(guest, `spctl --assess --type ${type} -vv ${path}`);
    isSo(ok && said.includes(': accepted') && said.includes(NOTARIZED), `it says: ${said}`);
  }

  answersTheSystem(guest, seconds = 5) {
    this.guests.try(guest, `~/screen in:UserNotificationCenter within:${seconds} click:Allow`);
  }

  async bringsAgentsBack(release) {
    const service = this.run('desk', `launchctl print ${SERVICE}`).match(/^\tpid = (\d+)$/m)?.[1];
    const answers = this.run('desk', 'lsof -nP -t -iTCP:7433 -sTCP:LISTEN');
    isSo(service && service === answers, `launchd runs ${service ?? 'nothing'}, and what answers is ${answers}`);
    this.run('desk', `${HAS_AGENTS}; meh restart`);
    await this.becomes('desk', "it didn't restart", (index) => runs(index, 'desk', release));
  }

  setsUp(guest) {
    const { guests } = this;
    const began = Date.now();
    guests.run(guest, `nohup /bin/bash -c ${quoted(WATCHES_THE_SETUP)} > ~/setup.log 2>&1 & echo $! > ~/setup.pid`);
    try {
      this.screen(guest, `click:Set up this ${this.itself}`, `within:${SECONDS_TO_SET_UP[this.chip]}`, "wait:I'll do this later");
      if (this.isHere) this.answersTheSystem(guest, 10);
    } catch (error) {
      guests.try(guest, `for one in $(pgrep -x mehd); do sample "$one" ${SECONDS_TO_SAMPLE} -mayDie; done >> ~/setup.log 2>&1`);
      throw error;
    } finally {
      this.took('setting this Mac up', Math.round((Date.now() - began) / 1000));
      const { out } = guests.try(guest, 'kill "$(cat ~/setup.pid)"; cat ~/setup.log');
      writeFileSync(join(this.pictures, `${this.name}-setup.log`), `${out}\n`);
    }
  }

  showsWhatWasSaid(guest, said) {
    this.screen(guest, `read:${said.split('\n')[0]}`);
  }

  opens(guest, path) {
    this.guests.run(guest, `nohup open ${path} > /tmp/open.log 2>&1 &`);
  }

  open(guest) {
    this.opens(guest, '/Applications/meh.app');
  }

  async reboot(guest) {
    this.guests.run(guest, 'pkill -x meh-app || [ $? = 1 ]');
    await this.guests.until(guest, '! pgrep -x meh-app', 'closing the app', 20);
    await sleep(SECONDS_TO_FORGET_AN_APP * 1000);
    const before = this.guests.run(guest, 'sysctl -n kern.bootsessionuuid');
    this.guests.run(guest, '(sleep 0.5; sudo shutdown -r now) > /dev/null 2>&1 &');
    await this.guests.until(guest, `[ "$(sysctl -n kern.bootsessionuuid)" != ${before} ]`, 'the reboot', 90);
    await this.guests.isUp(guest);
    isSo(!this.isRunning(guest), 'macOS opened the app again, and that starts mehd too');
    await this.guests.opens(guest);
  }
}

const isolated = (home) => (home.isHere ? sendsNoReports : reachesNothingElse)(home);

const sendsNoReports = (home) => {
  home.skip(ALONE, "GitHub's computer needs the internet");
  return home.check('The Mac reaches our release server, and sends no reports', () => {
    home.run('desk', 'curl -fsS -m 5 -o /dev/null https://meh.tools/install');
    isSo(!home.guests.try('desk', `curl -sS -m 5 -o /dev/null https://${REPORTS_GO_TO}`).ok, 'it could send reports');
  });
};

const reachesNothingElse = (home) => home.check(ALONE, () => {
  home.run('desk', 'curl -fsS -m 5 -o /dev/null https://meh.tools/install');
  const tries = [
    ['curl -sS -m 3 https://1.1.1.1', NO_ROUTE],
    ['curl -sS -m 3 http://192.168.64.1:7433', NO_ROUTE],
    ['curl -sS -m 3 http://192.168.1.1', NO_ROUTE],
    ["curl -sS -m 3 'https://[2606:4700:4700::1111]'", NO_ROUTE],
    ['curl -sS -m 3 https://github.com', NO_NAME],
  ];
  for (const [script, expected] of tries) {
    const { code, said } = home.guests.try('desk', script);
    isSo(expected.includes(code), `${script} ended with ${code}: ${said}`);
  }
  const lists = (script, always) => {
    const said = home.guests.run('desk', script);
    isSo(said.includes(always), `${script} doesn't list ${always}: ${said}`);
    return said.split('\n').map((line) => line.trim().split(/\s+/));
  };
  const goesOut = ([, gateway, , through]) => /^en\d/.test(through ?? '') && /^(\d+\.|[\da-f]*:[\da-f:]*%?)/.test(gateway) && !/^([\da-f]{1,2}:){5}[\da-f]{1,2}$/.test(gateway);
  const routes = [...lists('netstat -rn -f inet', '127.0.0.1'), ...lists('netstat -rn -f inet6', '::1')].filter(goesOut);
  isSo(!routes.length, `it has a way out: ${routes.map((row) => row.join(' ')).join(', ')}`);
  const neighbours = [...lists('arp -an', '224.0.0.251'), ...lists('ndp -an', 'fe80::1%lo0')]
    .filter((row) => /(:[\da-f]{1,2}){5}/.test(row.join(' ')) && !row.includes('permanent'));
  isSo(!neighbours.length, `it isn't alone on its network: ${neighbours.map((row) => row.join(' ')).join(', ')}`);
});

const blocksABadApp = (home) => home.check("Gatekeeper is on, and blocks an app that nobody signed", async () => {
  const { guests } = home;
  isSo(guests.run('desk', 'spctl --status --verbose') === 'assessments enabled\ndeveloper id enabled', "it isn't set like on a new Mac");
  guests.run('desk', `mkdir -p ~/bad/Bad.app/Contents/MacOS && cd ~/bad && cat > Bad.app/Contents/Info.plist &&
    printf '#!/bin/sh\\ntouch /tmp/bad-ran\\n' > Bad.app/Contents/MacOS/bad && chmod 755 Bad.app/Contents/MacOS/bad && cp -R Bad.app Worse.app`, { input: BAD });
  home.opens('desk', '~/bad/Bad.app');
  await guests.until('desk', 'test -e /tmp/bad-ran', 'opening it without a quarantine', 20);
  guests.run('desk', `rm /tmp/bad-ran; xattr -r -w com.apple.quarantine ${FROM_A_BROWSER} ~/bad/Worse.app`);
  if (!home.seesGatekeeperAsk) {
    const { ok, said } = guests.try('desk', 'spctl --assess --type execute -vv ~/bad/Worse.app');
    isSo(!ok && said.includes(': rejected'), `it says: ${said}`);
    return;
  }
  home.opens('desk', '~/bad/Worse.app');
  home.dialog('desk', 'wait:“Worse” Not Opened', 'click:Done');
  isSo(!home.isThere('desk', '/tmp/bad-ran'), 'it ran anyway');
});

async function installs(home, release) {
  const { guests, disk } = home;
  await home.check('The disk image opens like a download, and Finder copies the app to Applications', async () => {
    await home.gets('desk', release, [`mehd-darwin-${home.chip}`, disk]);
    guests.run('desk', `cp ~/releases/${release.name}/${disk} ~/Downloads/ && cd ~/Downloads && xattr -w com.apple.quarantine ${FROM_A_BROWSER} ${disk}`);
    const has = guests.run('desk', `sha256sum ~/Downloads/${disk} | cut -d " " -f 1`);
    isSo(has === sumOf(join(release.folder, disk)), 'another disk image arrived');
    home.opens('desk', `~/Downloads/${disk}`);
    await guests.until('desk', 'test -d /Volumes/meh/meh.app', 'opening the disk image', 30);
    guests.run('desk', copyWithFinder(SECONDS_TO_COPY * guests.patience), { seconds: SECONDS_TO_COPY + 10 });
    guests.run('desk', 'xattr -p com.apple.quarantine /Applications/meh.app');
  });
  await home.check('Apple signed and notarized all of it, as one team', () => home.hasAppleSignatures('desk', release, '/Applications/meh.app'));
  await home.check('Gatekeeper lets the app open, and it draws', async () => {
    home.isNotarized('desk', '/Applications/meh.app', 'execute');
    if (!home.seesGatekeeperAsk) guests.run('desk', 'sudo xattr -d -r com.apple.quarantine /Applications/meh.app; ! xattr -p com.apple.quarantine /Applications/meh.app 2> /dev/null');
    home.open('desk');
    if (home.seesGatekeeperAsk) {
      const asks = 'wait:“meh” is an app downloaded from the Internet*';
      home.dialog('desk', asks);
      await home.pictureOfTheSystem('desk', '0-gatekeeper', () => home.dialog('desk', 'within:2', asks));
      home.dialog('desk', 'click:Open');
    }
    home.screen('desk', 'wait:Continue');
    await home.picture('desk', '1-welcome', 'Continue');
    const chips = guests.run('desk', 'lipo -archs "$(ps -o comm= -p "$(pgrep -x meh-app)")"');
    isSo(chips === { arm64: 'arm64', x64: 'x86_64' }[home.chip], `it runs as ${chips}`);
  });
}

const household = async (home, release) => {
  home.version = release.version;
  await home.add('desk', release.isNightly ? home.offered : release.name);
  if (release.isNightly) {
    await home.guests.send('desk', join(home.releases, home.offered), ['notice'], `${home.guests.home}/releases/${home.offered}`);
    home.offers(release);
  }
  await isolated(home);
  await blocksABadApp(home);
  await installs(home, release);
  await setsUpByItself(home, release);
  return showsAThread(home);
};

const app = (name, chip) => async (given) => {
  const home = new Mac({ ...given, name, chip });
  const release = mehdOf(given.release, chip);
  try {
    const thread = await household(home, release);
    await rebooted(home, ['desk'], release, [thread]);
  } finally {
    home.end();
  }
};

async function command(given) {
  const home = new Mac({ ...given, name: 'mac-command' });
  const release = mehdOf(given.release, 'arm64');
  try {
    await home.add('desk', release.name);
    await isolated(home);
    await home.check('The install command says where the Mac app is', async () => {
      await home.gets('desk', release, ['mehd-darwin-arm64']);
      const { ok, said } = home.guests.try('desk', `${INSTALL} -s -- --app`);
      isSo(!ok && said.includes('on a Mac, get the app from https://meh.tools'), `it said: ${said}`);
    });
    await installsByCommand(home, release, 'mehd-darwin-arm64');
  } finally {
    home.end();
  }
}

async function update(given) {
  if (!given.previous) return given.skip('Updates of the Mac app from the last release', "there's no release before this one");
  const home = new Mac({ ...given, name: 'mac-update' });
  const [release, previous] = [given.release, given.previous].map((one) => mehdOf(one, 'arm64'));
  try {
    const thread = await household(home, previous);
    await home.check('The new release arrives', () => home.gets('desk', release, ['mehd-darwin-arm64', home.disk]));
    await refusesAWrongSignature(home, release, previous);
    await theGatewayUpdates(home, release);
    await theAppUpdates(home, release, thread);
    await home.check('Apple signed and notarized the updated app too, as the same team', () => {
      const team = home.hasAppleSignatures('desk', release, '/Applications/meh.app');
      home.isNotarized('desk', '/Applications/meh.app', 'execute');
      const before = home.teamOf('desk', `~/releases/${previous.name}/${home.disk}`);
      isSo(team === before, `team ${before} signed the release before, and ${team} this one`);
    });
    await home.check('The thread from before goes on', () => home.answers('desk', thread, 'quick: and what does add do'));
    await rebooted(home, ['desk'], release, [thread]);
  } finally {
    home.end();
  }
}

export const macs = { mac: app('mac', 'arm64'), 'mac-x64': app('mac-x64', 'x64'), 'mac-command': command, 'mac-update': update };
