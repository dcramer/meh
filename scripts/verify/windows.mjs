import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { PATHS, darkZone, isSo, refusesAWrongSignature, runs, showsAThread, showsApp, theAppUpdates, theGatewayUpdates } from './home.mjs';
import { Linux, isolated } from './linux.mjs';
import { sumOf } from './record.mjs';

const INSTALLER = 'meh-windows-x64.exe';
const FOLDER = '$env:LOCALAPPDATA\\Programs\\meh';
const REGISTERED = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\meh';
const MEHDS = ['linux-x64', 'linux-arm64', 'darwin-x64', 'darwin-arm64'].map((name) => `mehd-${name}`);
const MORE = 'quick: and what does add do';
const SHORTCUT = '$env:APPDATA\\Microsoft\\Windows\\Start Menu\\Programs\\meh.lnk';
const OPENS = `explorer.exe "${SHORTCUT}"; exit 0`;
const SCREEN = readFileSync(join(import.meta.dirname, 'screen.ps1'));
const LONGEST_SHOWN = 300;
const ASKS_ABOUT_THE_NETWORK = 'Windows Security';
const quoted = (text) => `'${text.replaceAll("'", "''")}'`;

export class Windows extends Linux {
  constructor(given) {
    super({ ...given, memory: '14g', at: 'pc' });
  }

  async addPc(guest) {
    const { guests } = this;
    guests.boot(guest, { image: 'windows', memory: '6G' });
    await this.isUp(guest);
    this.pcRuns(guest, `tzutil /s '${darkZone().windows}'; exit $LASTEXITCODE`, { asSystem: true });
    this.isDark(guest, Number(this.pcRuns(guest, '[TimeZoneInfo]::ClearCachedData(); (Get-Date).Hour')));
    await this.pcUntil(guest, "[IO.File]::WriteAllText('C:\\Windows\\System32\\drivers\\etc\\hosts', '10.1.1.2 meh.tools')", 'naming the release server', 20, { asSystem: true });
    this.pcRuns(guest, `
      [IO.File]::WriteAllBytes('C:\\verify\\screen.ps1', [Convert]::FromBase64String('${SCREEN.toString('base64')}'))
      Set-Content $env:TEMP\\ca.pem ${quoted(guests.inside('cat', '/tmp/state/ca.pem'))}
      Import-Certificate $env:TEMP\\ca.pem -CertStoreLocation Cert:\\LocalMachine\\Root | Out-Null`, { asSystem: true });
  }

  async isUp(guest) {
    await this.pcUntil(guest, 'exit 0', 'starting', 240, { asSystem: true });
    await this.pcUntil(guest, 'Get-Process explorer | Out-Null', 'its desktop', 120);
  }

  pcRuns(guest, script, options) {
    const { ok, code, said, out } = this.guests.tryWindows(guest, script, options);
    if (!ok) throw new Error(`${guest} ended with ${code}: ${script.trim().slice(0, LONGEST_SHOWN)}\n${said}`);
    return out;
  }

  async pcUntil(guest, script, what, seconds, options) {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const { ok, out, said } = this.guests.tryWindows(guest, script, { seconds: 15, ...options });
      if (ok) return out;
      isSo(Date.now() < end, `${what} didn't happen on ${guest} within ${seconds} seconds: ${said}`);
      await sleep(500);
    }
  }

  screen(guest, ...steps) {
    if (guest !== this.at) return super.screen(guest, ...steps);
    const seconds = 90 + steps.reduce((sum, step) => sum + Number(step.match(/^within:(\d+)$/)?.[1] ?? 0), 0);
    return this.pcRuns(guest, `& C:\\verify\\screen.ps1 ${steps.map(quoted).join(' ')}`, { seconds });
  }

  open(guest) {
    this.pcRuns(guest, OPENS);
  }

  async refusesTheFirewallQuestion(guest) {
    const inFront = () => this.screen(guest, 'front:');
    const comes = Date.now() + 15_000;
    const isAsked = () => inFront() === ASKS_ABOUT_THE_NETWORK;
    while (!isAsked()) {
      if (Date.now() > comes) return;
      await sleep(500);
    }
    await this.pictureOfTheSystem(guest, '2-firewall', () => isSo(isAsked(), `${ASKS_ABOUT_THE_NETWORK} isn't in front`));
    const goes = Date.now() + 20_000;
    while (isAsked()) {
      isSo(Date.now() < goes, `${inFront()} stays in front of the app`);
      this.guests.qmp(guest, { execute: 'send-key', arguments: { keys: [{ type: 'qcode', data: 'esc' }] } });
      await sleep(1000);
    }
  }

  showsWhatWasSaid(guest, said) {
    this.screen(guest, `wait:${said.split('\n')[0]}`);
  }

  isInstalled(guest, { version, folder }) {
    const its = JSON.parse(this.pcRuns(guest, `
      $mehds = @{}
      Get-ChildItem "${FOLDER}\\mehd-*" | ForEach-Object { $mehds[$_.Name] = (Get-FileHash $_.FullName).Hash.ToLower() }
      @{ version = (Get-Item "${FOLDER}\\meh.exe").VersionInfo.ProductVersion; listed = (Get-ItemProperty '${REGISTERED}').DisplayVersion; mehds = $mehds } | ConvertTo-Json -Compress`));
    isSo(its.version === version, `meh.exe is ${its.version}`);
    isSo(its.listed === version, `Windows lists it as ${its.listed}`);
    for (const name of MEHDS) isSo(its.mehds[name] === sumOf(join(folder, name)), `it carries another ${name}`);
    const { said } = this.guests.tryWindows(guest, `$ErrorActionPreference = 'Continue'; & "${FOLDER}\\speech\\meh-speech.exe"; exit $LASTEXITCODE`);
    isSo(said.includes('say where the model is'), `what turns speech into text doesn't start: ${said}`);
  }

  devices() {
    return this.guests.names().filter((name) => name !== this.at);
  }

  runsAs(guest) {
    return this.pcRuns(guest, '(Get-Process meh -ErrorAction SilentlyContinue).Id');
  }

  async closes(guest) {
    this.pcRuns(guest, 'Stop-Process -Name meh -Force -ErrorAction SilentlyContinue');
    await this.pcUntil(guest, 'if (Get-Process meh -ErrorAction SilentlyContinue) { exit 1 }', 'closing the app', 20);
  }

  async reboot(guest) {
    if (guest !== this.at) return super.reboot(guest);
    const booted = '(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.Ticks';
    const before = this.pcRuns(guest, booted, { asSystem: true });
    this.guests.tryWindows(guest, 'shutdown /r /t 0', { asSystem: true });
    await this.pcUntil(guest, `if (${booted} -eq ${before}) { exit 1 }`, 'the reboot', 240, { asSystem: true });
    await this.isUp(guest);
  }
}

async function household(home, release) {
  const { check } = home;
  home.version = release.version;
  await home.add('desk');
  await home.addPc('pc');
  if (release.isNightly) home.offers(release);
  await isolated(home, 'desk');
  await check('The PC reaches the release server, and nothing else', () => {
    home.pcRuns('pc', 'curl.exe --ssl-no-revoke -fsS -m 5 -o NUL https://meh.tools/install; exit $LASTEXITCODE');
    for (const [script, expected] of [['curl.exe --ssl-no-revoke -sS -m 3 https://1.1.1.1', [7, 28]], ['curl.exe --ssl-no-revoke -sS -m 3 http://10.1.1.2:7433', [7, 28]], ['curl.exe --ssl-no-revoke -sS -m 3 https://github.com', [6, 28]]]) {
      const { code, said } = home.guests.tryWindows('pc', `$ErrorActionPreference = 'Continue'; ${script}; exit $LASTEXITCODE`);
      isSo(expected.includes(code), `${script} ended with ${code}: ${said}`);
    }
  });
  await check('The installer puts the release there, and opens it', async () => {
    const to = '$env:USERPROFILE\\Downloads\\' + INSTALLER;
    home.pcRuns('pc', `curl.exe --ssl-no-revoke -fsS -o "${to}" https://meh.tools/releases/${release.name}/${INSTALLER}; if ($LASTEXITCODE) { exit $LASTEXITCODE }; explorer.exe "${to}"; exit 0`, { seconds: 120 });
    home.screen('pc', 'within:120', 'wait:Continue');
    await home.picture('pc', '1-welcome', 'Continue');
    home.isInstalled('pc', release);
  });
  await check('The app connects to a gateway on another computer', async () => {
    home.getsMehd('desk', release);
    home.run('desk', 'meh setup gateway');
    home.pair('desk');
    await home.becomes('desk', "the gateway doesn't run the release's mehd", (index) => runs(index, 'desk', release));
    const link = home.guests.run('desk', `${PATHS}; meh setup code | grep -o "https://[^ ]*"`);
    home.screen('pc', 'click:Continue', 'wait:Connect');
    await home.refusesTheFirewallQuestion('pc');
    home.screen('pc', 'click:Connect', "click:Can't get to it?", 'wait:Link or SSH name');
    await home.picture('pc', '3-connect', 'Link or SSH name');
    home.screen('pc', 'click:Link or SSH name', `paste:${link}`, 'press:{ENTER}');
    await home.leavesTheRest('pc', release);
    await home.becomes('desk', "the app doesn't say it's this release", (index) => showsApp(index, release));
  });
  return [await showsAThread(home)];
}

const comesBack = (home, release, threads) => home.check('After a reboot the app connects again, and the thread goes on', async () => {
  await home.reboot('pc');
  home.open('pc');
  home.screen('pc', 'within:60', 'click:Quick: *', 'wait:Copy message');
  await home.becomes('desk', "the app didn't connect again", (index) => showsApp(index, release));
  for (const thread of threads) await home.answers('desk', thread, MORE);
  home.screen('pc', `wait:${MORE}`);
  await home.showsConversation('pc');
  await home.picture('pc', '8-rebooted', 'Settings', 'Message');
});

export async function windows(given) {
  const home = new Windows({ ...given, name: 'windows' });
  try {
    await comesBack(home, given.release, await household(home, given.release));
    await home.check('Uninstalling it the way Windows does leaves only ~/.meh', async () => {
      await home.closes('pc');
      home.pcRuns('pc', `
        if ((Get-ItemProperty '${REGISTERED}').QuietUninstallString -notmatch '^"(.+)" (/S)$') { throw 'Windows has no command to uninstall it' }
        exit (Start-Process $matches[1] $matches[2] -Wait -PassThru).ExitCode`, { seconds: 90 });
      await home.pcUntil('pc', `$left = "${FOLDER}", "$env:LOCALAPPDATA\\meh", "${SHORTCUT}", '${REGISTERED}' | Where-Object { Test-Path $_ }; if ($left) { $left; exit 1 }`, 'removing all of it', 30);
    });
  } finally {
    home.end();
  }
}

export async function windowsUpdate(given) {
  const { release, previous } = given;
  if (!previous) return given.skip('Updates from the last release', "there's no release before this one");
  const home = new Windows({ ...given, name: 'windows-update', offered: previous.name });
  try {
    const threads = await household(home, previous);
    await refusesAWrongSignature(home, release, previous);
    await theGatewayUpdates(home, release);
    await theAppUpdates(home, release, threads[0]);
    await home.check('The update replaced everything it brings', () => home.isInstalled('pc', release));
    await comesBack(home, release, threads);
  } finally {
    home.end();
  }
}
