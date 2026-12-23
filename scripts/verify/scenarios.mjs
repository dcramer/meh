import { INSTALL, installsByCommand, isSo, rebooted, refusesAWrongSignature, runs, setsUpByItself, showsAThread, theAppUpdates, theGatewayUpdates } from './home.mjs';
import { Linux, isolated } from './linux.mjs';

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
  home.version = release.version;
  let threads;
  await Promise.all([home.add('desk'), home.add('atlas')]);
  await isolated(home, 'desk');
  await isolated(home, 'atlas');
  await check('The install command installs the app, and its icon opens it', async () => {
    const said = home.run('desk', `${INSTALL} -s -- --app`);
    isSo(said.includes('Open meh from your applications'), `it said: ${said}`);
    home.open('desk');
    home.screen('desk', 'wait:Continue');
    await home.picture('desk', '1-welcome', 'Continue');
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
    await home.picture('desk', '5-devices', 'atlas joined');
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
    await theAppUpdates(home, release, threads[0]);
    await check('Threads from before go on, on both devices', async () => {
      for (const thread of threads) await home.answers('desk', thread, 'quick: and what does add do');
    });
    await rebooted(home, ['desk', 'atlas'], release, threads);
  } finally {
    home.end();
  }
}
