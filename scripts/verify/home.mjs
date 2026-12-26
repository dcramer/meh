import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { REBOOTED } from './record.mjs';

export const WALLPAPER = 'ff00ff';
const COLOURS_IN_TEXT = 8;
const SECONDS_FOR_A_PICTURE = 15;
const LOOKS_OF_A_BLINK = 2;
const EDGE = 24;
const AROUND_THE_PAGE = 8;
const [EVENING, MORNING] = [20, 6];
const STARTS_AT = EVENING + 1;
const ZONES = [{ unix: 'Etc/UTC', windows: 'UTC' }, { unix: 'Etc/GMT+8', windows: 'UTC-08' }, { unix: 'Etc/GMT-8', windows: 'Singapore Standard Time' }];
const MOST_OF_A_LOG = 1_000_000;
export const PATHS = 'export PATH=$HOME/.local/bin:$PATH';

export const isSo = (claim, otherwise) => {
  if (!claim) throw new Error(otherwise);
};

export const darkZone = (now = new Date()) => ZONES[Math.floor(((now.getUTCHours() - STARTS_AT + 24) % 24) / 8)];

const wallpaper = Number.parseInt(WALLPAPER, 16);
const isIn = ([left, top, width, height], [x, y, across, down], edge = 0) =>
  left >= x + edge && top >= y + edge && left + width <= x + across - edge && top + height <= y + down - edge;
const whyNotDrawn = (frame, place, window, density) => {
  const isWhole = isIn(place, window, AROUND_THE_PAGE * density) && isIn(place, [0, 0, frame.width, frame.height]);
  if (!isWhole) return `isn't completely in sight: it's at ${place.join(' ')}, and the window at ${window.join(' ')}`;
  const colours = frame.colours(place);
  if (!colours.has(wallpaper) && colours.size >= COLOURS_IN_TEXT) return '';
  return `isn't drawn: ${colours.size} colours${colours.has(wallpaper) ? ', and one is the wallpaper' : ''}`;
};
const within = ([left, top, width, height]) => [left + EDGE, top + EDGE, width - 2 * EDGE, height - 2 * EDGE];
const whatsNotDrawn = (frame, window, places, shows, density) => {
  const inside = window && frame.colours(within(window));
  if (inside?.size === 0) return `its window is only ${window.slice(2).join(' by ')}`;
  if (inside?.has(wallpaper)) return 'the wallpaper shows through the window';
  const missing = shows.map((name, index) => [name, whyNotDrawn(frame, places[index], window, density)]).filter(([, why]) => why);
  return missing.map(([name, why]) => `${name} ${why}`).join(', ');
};

export const devicesIn = (index) => Object.entries(index.workers).map(([id, worker]) => ({
  name: index.state.devices[id]?.name,
  online: worker.online,
  release: worker.release,
  sum: worker.build?.sum,
  takesOwn: worker.build?.takes_any === true || index.state.channel === 'dev',
  isProving: worker.is_proving,
  profiles: worker.profiles,
}));

export const runs = (index, name, { version, mehd }) => {
  const its = devicesIn(index).find((device) => device.name === name);
  return its?.online && its.release === version && its.sum === mehd && !its.isProving && !its.takesOwn && its;
};

export const showsApp = ({ apps }, { name }) => Object.values(apps).some((its) => its.online && its.release === name);

export const INSTALL = 'curl -fsSL https://meh.tools/install | sh';
export const REFUSED = [6, 7, 28];

export class Home {
  constructor({ name, project, itself, oldItself = itself, guests, pictures, check, drew, release, at = 'desk' }) {
    Object.assign(this, { name, project, itself, oldItself, guests, pictures, drew, at, tested: release.version, density: 1 });
    this.check = (what, does) => check(what, async () => {
      try {
        await does();
      } catch (error) {
        try {
          for (const guest of guests.names()) this.keeps(guests.screen(guest), `failed-${guest}`);
          for (const guest of this.devices()) this.keepsLog(guest);
        } catch (unseen) {
          error.message += `\nIt couldn't all be kept: ${unseen.message}`;
        }
        throw error;
      }
    });
  }

  run(guest, script, options) {
    return this.guests.run(guest, `${PATHS}; ${script}`, options);
  }

  isThere(guest, path) {
    return this.run(guest, `if [ -e ${path} ]; then echo yes; else echo no; fi`) === 'yes';
  }

  keeps(frame, name) {
    writeFileSync(join(this.pictures, `${this.name}-${name}.png`), frame.png());
  }

  picture(guest, name, ...shows) {
    return this.takes(guest, name, () => {
      const said = this.screen(guest, 'within:2', ...shows.map((one) => `where:${one}`), 'window');
      const places = said.split('\n').map((line) => line.trim().split(' ').map(Number));
      return { window: places.pop(), places };
    }, shows);
  }

  pictureOfTheSystem(guest, name, isThere) {
    return this.takes(guest, name, () => {
      isThere();
      return { places: [] };
    });
  }

  async takes(guest, name, looks, shows = []) {
    const end = Date.now() + SECONDS_FOR_A_PICTURE * 1000;
    let seen = [];
    let wrong = 'the screen never got still';
    for (;;) {
      const isOver = Date.now() > end;
      seen = [this.guests.screen(guest), ...seen].slice(0, LOOKS_OF_A_BLINK + 1);
      const [last, ...before] = seen;
      if (before.some((one) => one.is(last, this.stillPart))) {
        try {
          const { window, places } = looks();
          const frame = this.guests.screen(guest);
          const isStill = seen.some((one) => one.is(frame, this.stillPart));
          seen = [frame, ...seen];
          if (isStill) wrong = whatsNotDrawn(frame, window, places, shows, this.density);
          if (!wrong) {
            this.keeps(frame, name);
            this.drew(`${this.name}-${name}.png`, { scenario: this.name, step: name, version: this.version, window });
            return;
          }
        } catch (error) {
          wrong = error.message;
        }
      }
      isSo(!isOver, `the picture ${name} isn't right: ${wrong}`);
      await sleep(300);
    }
  }

  keepsLog(guest) {
    const { out } = this.guests.try(guest, `tail -c ${MOST_OF_A_LOG} ~/.meh/mehd.log`);
    writeFileSync(join(this.pictures, `${this.name}-failed-${guest}.log`), out);
  }

  where(guest, name) {
    return this.screen(guest, `where:${name}`).split(' ').map(Number);
  }

  async isDrawn(guest, name, place) {
    const window = this.screen(guest, 'window').trim().split(' ').map(Number);
    const end = Date.now() + 10_000;
    for (;;) {
      const why = whyNotDrawn(this.guests.screen(guest), place, window, this.density);
      if (!why) return;
      isSo(Date.now() < end, `${name} ${why}`);
      await sleep(500);
    }
  }

  offers({ name, isNightly }) {
    this.guests.internet(isNightly ? 'nightly' : 'offered', name);
  }

  async switchesToNightlies() {
    const { at } = this;
    this.run('desk', 'meh update --check');
    await this.closes(at);
    this.open(at);
    await this.withoutQuestions(at, () => this.screen(at, 'within:3', 'click:Settings'), 30);
    this.screen(at, 'click:Devices', 'click:Channel: *', 'click:Nightly', 'wait:Channel: Nightly');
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
    const words = said.map(({ text }) => text?.trim()).find(Boolean);
    isSo(words, 'the agent said nothing');
    return words;
  }

  async start(guest, device) {
    await this.becomes(guest, `no agent is signed in on ${device}`, (index) =>
      !Object.keys(index.state.profiles).length || devicesIn(index).find(({ name }) => name === device)?.profiles.length);
    return this.run(guest, `meh-verify ~/client start ${device} ${this.project} 'quick: explain what calc.py does'`);
  }

  async answers(guest, thread, words) {
    const { seq } = this.index(guest).threads[thread].summary;
    this.run(guest, `meh-verify ~/client say ${thread} '${words}'`);
    return this.finishes(guest, thread, seq);
  }

  async leavesTheRest(guest, release) {
    this.screen(guest, "click:I'll do this later");
    const offersExtensions = release.version === this.tested || this.shows(guest, 'Continue', 10);
    if (offersExtensions) {
      this.screen(guest, 'wait:Continue');
      await this.picture(guest, '3b-extensions', 'Continue');
      this.screen(guest, 'click:Continue');
    }
    this.screen(guest, 'wait:Settings');
  }

  shows(guest, name, seconds) {
    try {
      this.screen(guest, `within:${seconds}`, `wait:${name}`);
      return true;
    } catch {
      return false;
    }
  }

  async showsConversation(guest) {
    const [left, bottom, width] = this.where(guest, 'Message');
    const [, header, , tall] = this.where(guest, 'Show the side panel');
    const top = header + tall + 20;
    await this.isDrawn(guest, 'the conversation', [left, top, width, bottom - 40 - top]);
  }

  async showsThread(guest, said, name) {
    this.showsWhatWasSaid(guest, said);
    await this.showsConversation(guest);
    await this.picture(guest, name, 'Settings', 'Message');
  }

  isDark(guest, hour) {
    isSo(hour >= EVENING || hour < MORNING, `it's ${hour} o'clock on ${guest}, so the app shows a sun`);
  }

  choosesItself(guest, release) {
    this.screen(guest, 'click:Continue');
    if (release.version === this.tested || this.shows(guest, `This ${this.itself}`, 10)) {
      this.screen(guest, `click:This ${this.itself}`);
    } else {
      this.itself = this.oldItself;
      this.screen(guest, `click:No, set up this ${this.itself}`);
    }
    this.screen(guest, `wait:Set up this ${this.itself}`);
  }

  setsUp(guest) {
    this.screen(guest, `click:Set up this ${this.itself}`, "wait:I'll do this later");
  }

  answersTheSystem() {}

  whatTheSystemAsks() {
    return '';
  }

  async withoutQuestions(guest, does, seconds) {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const asks = this.whatTheSystemAsks(guest);
      isSo(!asks, `the system asks something first: ${asks}`);
      try {
        return does();
      } catch (error) {
        if (Date.now() > end) throw error;
      }
      await sleep(500);
    }
  }

  bringsAgentsBack() {}

  devices() {
    return this.guests.names();
  }

  runsAs(guest) {
    return this.guests.try(guest, 'pgrep -x meh-app').out;
  }

  async closes(guest) {
    this.guests.try(guest, 'pkill -x meh-app');
    await this.guests.until(guest, '! pgrep -x meh-app', 'closing the app', 20);
  }

  showsWhatWasSaid(guest) {
    this.screen(guest, 'wait:Copy message');
  }

  end() {
    this.guests.end();
  }
}

export const rebooted = (home, guests, release, threads) => (home.isHere ? home.skip(REBOOTED, "a restart ends GitHub's job") : home.check(REBOOTED, async () => {
  await Promise.all(guests.map((guest) => home.reboot(guest)));
  for (const guest of guests) await home.becomes('desk', `${guest} didn't come back`, (index) => runs(index, guest, release), 90);
  await home.bringsAgentsBack(release);
  for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
}));

export async function installsByCommand(home, release, file) {
  const { check } = home;
  await check('The install command refuses a damaged download', () => {
    home.guests.internet('damaged', file);
    const { ok, said } = home.guests.try('desk', INSTALL);
    home.guests.internet('damaged', '');
    isSo(!ok && said.includes('the download is damaged'), `it said: ${said}`);
    isSo(!home.isThere('desk', '~/.local/bin/mehd'), 'it installed it anyway');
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
  await check('mehd itself reaches meh.tools, and trusts it', () => {
    home.guests.internet('asked', '');
    home.run('desk', 'meh update --check');
    const asked = home.guests.asked().filter(({ path }) => path === '/releases/notice');
    isSo(asked.some(({ code }) => code === 200), `it got no notice: ${JSON.stringify(asked)}`);
  });
  await rebooted(home, ['desk'], release, [thread]);
}

export async function setsUpByItself(home, release) {
  const { check } = home;
  await check('The app sets this computer up with the mehd it carries', async () => {
    isSo(!home.isThere('desk', '~/.local/bin/mehd'), 'there was a mehd before');
    home.choosesItself('desk', release);
    home.answersTheSystem('desk');
    await home.picture('desk', '2-where', `Set up this ${home.itself}`);
    await home.setsUp('desk');
    await home.picture('desk', '3-project', "I'll do this later");
    await home.leavesTheRest('desk', release);
    home.pair('desk');
    await home.becomes('desk', "it doesn't run the release's mehd", (index) => runs(index, 'desk', release));
    await home.becomes('desk', "the app doesn't say it's this release", (index) => showsApp(index, release));
  });
}

export async function showsAThread(home) {
  const { at } = home;
  let thread;
  await home.check('A thread shows in the app, and is drawn', async () => {
    thread = await home.start('desk', 'desk');
    const said = await home.finishes('desk', thread);
    home.screen(at, 'click:Quick: *');
    await home.showsThread(at, said, '4-thread');
  });
  return thread;
}

export async function refusesAWrongSignature(home, release, previous) {
  const { guests } = home;
  await home.check('A release with a wrong signature is refused, and the old one runs on', async () => {
    guests.internet('damaged', 'release.txt.sig');
    home.offers(release);
    if (release.isNightly) await home.switchesToNightlies();
    guests.try('desk', `${PATHS}; meh update`);
    await home.becomes('desk', "it didn't say why it refuses it", ({ work }) => work['builds/']?.trouble?.includes("isn't signed with a key of meh's"));
    const taken = guests.asked().filter(({ path }) => path.startsWith(`/releases/${release.name}/mehd-`));
    isSo(!taken.length, `it fetched ${taken.map(({ path }) => path).join(', ')} anyway`);
    for (const guest of home.devices()) isSo(runs(home.index('desk'), guest, previous), `${guest} runs something else`);
  });
  await home.check('The app refuses it too, and the old one runs on', async () => {
    const { at } = home;
    await home.closes(at);
    home.open(at);
    home.screen(at, 'click:Settings', 'click:Devices');
    const before = home.runsAs(at);
    await home.withoutQuestions(at, () => isSo(/['"]Try again['"]/.test(home.screen(at, 'see')), "it doesn't say that it couldn't update"), 60);
    await home.picture(at, '5b-refused', 'Try again');
    const taken = guests.asked().filter(({ path }) => path.startsWith(`/releases/${release.name}/meh-`));
    isSo(!taken.length, `it fetched ${taken.map(({ path }) => path).join(', ')} anyway`);
    isSo(before && home.runsAs(at) === before, 'the app started again');
    guests.internet('damaged', '');
  });
}

export async function theGatewayUpdates(home, release, others = []) {
  const name = others.length ? 'The gateway tries the update first, and only then the other device gets it' : 'The gateway tries the update, and keeps it';
  await home.check(name, async () => {
    home.run('desk', 'meh update');
    let [tried, passed, tooEarly] = [false, false, false];
    await home.becomes('desk', "they didn't all update", (index) => {
      const has = (guest) => devicesIn(index).find((device) => device.name === guest);
      tooEarly ||= !passed && others.some((guest) => has(guest)?.release === release.version);
      tried ||= has('desk')?.release === release.version && has('desk').isProving;
      passed ||= Boolean(runs(index, 'desk', release));
      return passed && others.every((guest) => runs(index, guest, release));
    }, 200);
    isSo(tried, 'the gateway kept it without a trial');
    isSo(!tooEarly, "the other device updated before the gateway's trial was over");
  });
}

export async function theAppUpdates(home, release, thread) {
  const { at } = home;
  await home.check('The app updates itself, opens again and shows the thread', async () => {
    const said = await home.finishes('desk', thread);
    await home.closes(at);
    home.open(at);
    home.screen(at, 'click:Settings', 'click:Devices');
    await home.withoutQuestions(at, () => home.screen(at, 'within:3', 'wait:Restart to update'), 90);
    await home.picture(at, '6-update', 'Restart to update');
    const before = home.runsAs(at);
    isSo(before, "the app doesn't run");
    home.screen(at, 'click:Restart to update');
    await home.withoutQuestions(at, () => {
      const now = home.runsAs(at);
      isSo(now && now !== before, "the app didn't open again");
    }, 120);
    await home.withoutQuestions(at, () => home.screen(at, 'within:3', 'wait:Settings'), 30);
    home.version = release.version;
    await home.showsThread(at, said, '7-updated');
    await home.becomes('desk', "the app isn't the new one", (index) => showsApp(index, release));
  });
}
