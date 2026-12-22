import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

export const WALLPAPER = 'ff00ff';
const COLOURS_IN_TEXT = 8;
export const PATHS = 'export PATH=$HOME/.local/bin:$PATH';

export const isSo = (claim, otherwise) => {
  if (!claim) throw new Error(otherwise);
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

export const showsApp = ({ apps }, { version }) => Object.values(apps).some((its) => its.online && its.release === version);

export const INSTALL = 'curl -fsSL https://meh.tools/install | sh';
export const REFUSED = [6, 7, 28];

export class Home {
  constructor({ name, project, itself, guests, pictures, check }) {
    Object.assign(this, { name, project, itself, guests, pictures });
    this.check = (what, does) => check(what, async () => {
      try {
        await does();
      } catch (error) {
        try {
          for (const guest of guests.names()) this.picture(guest, `failed-${guest}`);
        } catch (unseen) {
          error.message += `\nThere's no picture of it: ${unseen.message}`;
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

  showsWhatWasSaid(guest) {
    this.screen(guest, 'wait:Copy message');
  }

  end() {
    this.guests.end();
  }
}

export const rebooted = (home, guests, release, threads) => home.check('After a reboot they run by themselves, and the threads go on', async () => {
  await Promise.all(guests.map((guest) => home.reboot(guest)));
  for (const guest of guests) await home.becomes('desk', `${guest} didn't come back`, (index) => runs(index, guest, release), 90);
  await home.bringsAgentsBack(release);
  for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
});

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
    home.screen('desk', 'click:Continue', `click:No, set up this ${home.itself}`, `wait:Set up this ${home.itself}`);
    home.answersTheSystem('desk');
    home.picture('desk', '2-where');
    home.screen('desk', `click:Set up this ${home.itself}`, "wait:I'll do this later");
    home.picture('desk', '3-project');
    home.screen('desk', "click:I'll do this later", 'wait:Continue');
    home.picture('desk', '4-extensions');
    home.screen('desk', 'click:Continue', 'wait:Settings');
    home.pair('desk');
    await home.becomes('desk', "it doesn't run the release's mehd", (index) => runs(index, 'desk', release));
    await home.becomes('desk', "the app doesn't say it's this release", (index) => showsApp(index, release));
  });
}

export async function showsAThread(home) {
  let thread;
  await home.check('A thread shows in the app, and is drawn', async () => {
    thread = await home.start('desk', 'desk');
    const said = await home.finishes('desk', thread);
    home.screen('desk', 'click:Quick');
    home.showsWhatWasSaid('desk', said);
    const [left, bottom, width] = home.where('desk', 'Message');
    const [, header, , tall] = home.where('desk', 'Show the side panel');
    const top = header + tall + 20;
    await home.isDrawn('desk', 'the conversation', [left, top, width, bottom - 40 - top]);
    await home.isDrawn('desk', 'Settings');
    home.picture('desk', '4-thread');
  });
  return thread;
}

const reopen = async (home, guest) => {
  home.guests.try(guest, 'pkill -x meh-app');
  await home.guests.until(guest, '! pgrep -x meh-app', 'closing the app', 20);
  home.open(guest);
};

export async function refusesAWrongSignature(home, release, previous) {
  const { guests } = home;
  await home.check('A release with a wrong signature is refused, and the old one runs on', async () => {
    guests.internet('damaged', 'release.txt.sig');
    guests.internet('offered', release.version);
    guests.try('desk', `${PATHS}; meh update`);
    await home.becomes('desk', "it didn't say why it refuses it", ({ work }) => work['builds/']?.trouble?.includes("isn't signed with a key of meh's"));
    const taken = guests.asked().filter(({ path }) => path.startsWith(`/releases/${release.version}/mehd-`));
    isSo(!taken.length, `it fetched ${taken.map(({ path }) => path).join(', ')} anyway`);
    for (const guest of guests.names()) isSo(runs(home.index('desk'), guest, previous), `${guest} runs something else`);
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

export async function theAppUpdates(home, release) {
  const { guests } = home;
  await home.check('The app updates itself and opens again', async () => {
    await reopen(home, 'desk');
    home.screen('desk', 'click:Settings', 'click:Devices');
    await home.withoutQuestions('desk', () => home.screen('desk', 'within:3', 'wait:Restart to update'), 90);
    home.picture('desk', '6-update');
    const before = guests.run('desk', 'pgrep -x meh-app');
    home.screen('desk', 'click:Restart to update');
    await home.withoutQuestions('desk', () => guests.run('desk', `pid=$(pgrep -x meh-app) && [ "$pid" != ${before} ]`), 40);
    await home.withoutQuestions('desk', () => home.screen('desk', 'within:3', 'wait:Settings'), 30);
    await home.isDrawn('desk', 'Settings');
    home.picture('desk', '7-updated');
    await home.becomes('desk', "the app isn't the new one", (index) => showsApp(index, release));
  });
}
