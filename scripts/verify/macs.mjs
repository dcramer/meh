import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { closeSync, mkdirSync, openSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { png } from '../look/png.mjs';
import { CERTIFY, KEPT, quoted, running } from './guests.mjs';

export const IMAGE = 'meh-verify-mac';
const CLONE = 'meh-verify-run-';
const MOST_SECONDS = 1800;
const SECONDS_TO_START = 120;
const SECONDS_TO_SEND = 120;
const SECONDS_FOR_A_LOOK = 4;
const SECONDS_TO_SHUT_DOWN = 60;
const SECONDS_TO_END = 20;
const SECONDS_TO_SET_A_CLOCK = 60;
const MOST_SECONDS_APART = 5;
const ASKS_FOR_THE_TIME = 'echo ready; read -r now && date -u "$now" > /dev/null && date +"clock %s"';
const PORT = 4000;
const [CORES, MEGABYTES] = [4, 8192];
const TART_HOME = join(KEPT, 'tart');
const env = { ...process.env, TART_HOME, TART_NO_AUTO_PRUNE: '1' };

const CABLE_TO_NOWHERE = `
use Socket;
$^F = 255;
socketpair(my $guest, my $nobody, AF_UNIX, SOCK_DGRAM, 0) or die "no cable: $!";
alarm shift @ARGV;
exec 'tart', 'run', '--no-graphics', '--no-audio', '--no-clipboard', '--no-usb-accessories',
  '--vsock-socket=${PORT}', '--net-fd=' . fileno($guest), @ARGV;
die "no tart: $!";
`;

export const tart = (args, options = {}) => execFileSync('tart', args, { env, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'], ...options });
export const machines = () => tart(['list', '--quiet', '--source', 'local']).split('\n').filter(Boolean);

const pause = (seconds) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, seconds * 1000);
const isOver = (pid) => /^(Z.*)?$/.test(spawnSync('ps', ['-o', 'stat=', '-p', `${pid}`], { encoding: 'utf8' }).stdout.trim());

const remove = (name) => {
  spawnSync('tart', ['delete', name], { env, stdio: 'ignore' });
  if (machines().includes(name)) throw new Error(`${name} is still there. Delete it with: TART_HOME=${TART_HOME} tart delete ${name}`);
};

export const removeLeftovers = () => {
  const left = [];
  for (const name of machines().filter((one) => one.startsWith(CLONE))) {
    try {
      spawnSync('tart', ['stop', '--timeout', '1', name], { env, stdio: 'ignore', timeout: SECONDS_TO_END * 1000 });
      remove(name);
    } catch (error) {
      left.push(error.message);
    }
  }
  if (left.length) throw new Error(left.join('\n'));
};

const dotsIn = (bmp) => {
  const [start, across, tall, bits] = [bmp.readUInt32LE(10), bmp.readInt32LE(18), bmp.readInt32LE(22), bmp.readUInt16LE(28)];
  if (bits !== 32) throw new Error(`the picture has ${bits} bits for each dot, and this reads 32`);
  const down = Math.abs(tall);
  return { across, down, at: (x, y) => start + ((tall > 0 ? down - 1 - y : y) * across + x) * 4 };
};

export class Macs {
  constructor(name, { from = IMAGE } = {}) {
    Object.assign(this, { name: `${CLONE}${name}`, from });
  }

  names() {
    return this.guest ? [this.guest] : [];
  }

  async boot(guest) {
    mkdirSync(TART_HOME, { recursive: true });
    removeLeftovers();
    running.add(this);
    tart(['clone', this.from, this.name]);
    tart(['set', this.name, '--cpu', `${CORES}`, '--memory', `${MEGABYTES}`, '--random-mac']);
    const log = openSync(join(KEPT, 'mac.log'), 'w');
    this.tart = spawn('perl', ['-e', CABLE_TO_NOWHERE, `${MOST_SECONDS}`, this.name], { env, stdio: ['ignore', log, log] });
    this.ended = once(this.tart, 'exit');
    closeSync(log);
    this.guest = guest;
    await this.isUp(guest);
  }

  async isUp(guest) {
    await this.until(guest, 'pgrep -x Finder && pgrep -x Dock', 'its desktop', SECONDS_TO_START);
    await this.setsItsClock(guest);
    this.run(guest, `pkill -x Terminal; screencapture -x /tmp/shot.png; sleep 1
      for one in 1 2 3; do ! ~/screen in:UserNotificationCenter see | grep -q Allow || ~/screen in:UserNotificationCenter click:Allow; done`);
  }

  async setsItsClock(guest) {
    const asking = spawn('tart', ['exec', '-i', this.name, '/bin/bash', '-c', `sudo /bin/bash -c ${quoted(ASKS_FOR_THE_TIME)}`],
      { env, stdio: ['pipe', 'pipe', 'pipe'], timeout: SECONDS_TO_SET_A_CLOCK * 1000 });
    const ended = once(asking, 'close');
    let [said, complained, told, apart] = ['', '', false, undefined];
    asking.stdin.on('error', () => {});
    asking.stderr.on('data', (data) => (complained += data));
    asking.stdout.on('data', (data) => {
      said += data;
      if (!told && said.includes('ready\n')) {
        told = true;
        asking.stdin.end(`${new Date().toISOString().replace(/^\d\d(\d\d)-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d).*/, '$2$3$4$5$1.$6')}\n`);
      }
      const its = said.match(/^clock (\d+)$/m)?.[1];
      if (its && apart === undefined) apart = Math.abs(Date.now() / 1000 - Number(its));
    });
    const [code] = await ended;
    if (code !== 0 || apart === undefined) throw new Error(`its clock can't be set. It ended with ${code}: ${said}${complained}`);
    if (apart > MOST_SECONDS_APART) throw new Error(`its clock may be ${apart.toFixed(1)} seconds off`);
  }

  try(guest, script, { input, seconds = 60 } = {}) {
    const ended = spawnSync('tart', ['exec', ...(input ? ['-i'] : []), this.name, '/bin/bash', '-lc', script],
      { env, input, encoding: 'utf8', maxBuffer: 1 << 28, timeout: seconds * 1000, killSignal: 'SIGKILL' });
    const said = `${ended.stdout ?? ''}${ended.stderr ?? ''}`.trim();
    return { ok: ended.status === 0, code: ended.status ?? `nothing after ${seconds} seconds`, said, out: (ended.stdout ?? '').trim() };
  }

  run(guest, script, options) {
    const { ok, code, said, out } = this.try(guest, script, options);
    if (!ok) throw new Error(`${guest} ended with ${code}: ${script}\n${said}`);
    return out;
  }

  async until(guest, script, what, seconds = 60) {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const { ok, out, said } = this.try(guest, script, { seconds: SECONDS_FOR_A_LOOK });
      if (ok) return out;
      if (this.tart?.exitCode != null) throw new Error(`the VM stopped before ${what}. ${join(KEPT, 'mac.log')} says why`);
      if (Date.now() > end) throw new Error(`${what} didn't happen on ${guest} within ${seconds} seconds: ${said}`);
      await sleep(1000);
    }
  }

  async send(guest, folder, names, to) {
    const receive = `mkdir -p ${quoted(to)} && ~/receive ${PORT} | (tar -xf - -C ${quoted(to)} && cat > /dev/null)`;
    const listening = spawn('tart', ['exec', this.name, '/bin/bash', '-c', `set -o pipefail; ${receive}`],
      { env, stdio: ['ignore', 'inherit', 'pipe'], timeout: SECONDS_TO_SEND * 1000 });
    const received = once(listening, 'exit');
    let said = '';
    const listens = await Promise.race([received.then(() => false), new Promise((ready) => {
      listening.stderr.on('data', (data) => (said += data).includes('listening') && ready(true));
    })]);
    if (!listens) throw new Error(`${guest} never listened for ${names.join(', ')}: ${said}`);
    const sending = spawn('/bin/bash', ['-c', `set -o pipefail; folder=$1; shift; tar -cf - -C "$folder" "$@" | nc -U vsock-${PORT}.sock`, 'bash', folder, ...names],
      { cwd: join(TART_HOME, 'vms', this.name), stdio: ['ignore', 'inherit', 'inherit'], timeout: SECONDS_TO_SEND * 1000 });
    const [[sent], [took]] = await Promise.all([once(sending, 'exit'), received]);
    if (sent !== 0 || took !== 0) throw new Error(`${guest} didn't get ${names.join(', ')}. Sending ended with ${sent}, and receiving with ${took}: ${said}`);
  }

  serve(guest, offered) {
    this.run(guest, `rm -rf ~/state; sh -euc ${quoted(CERTIFY)} sh ${offered} ~/state
      sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain ~/state/ca.pem`);
    return this.opens(guest);
  }

  async opens(guest) {
    this.run(guest, 'sudo nohup /opt/node/bin/node ~/internet.mjs ~/releases ~/state > ~/internet.log 2>&1 &');
    await this.until(guest, 'nc -z 127.0.0.1 443', 'the release server', 20);
  }

  internet(name, says) {
    this.run(this.guest, `printf %s ${quoted(says)} > ~/state/${name}`);
  }

  asked() {
    return this.run(this.guest, 'cat ~/state/asked').split('\n').filter(Boolean).map((line) => JSON.parse(line));
  }

  bytes(guest, script) {
    return tart(['exec', this.name, '/bin/bash', '-c', script], { encoding: 'buffer', timeout: 30_000 });
  }

  screen(guest) {
    return this.bytes(guest, 'screencapture -x -t bmp /tmp/shot.bmp && cat /tmp/shot.bmp');
  }

  png(screen) {
    const { across, down, at } = dotsIn(screen);
    const rows = Buffer.alloc(down * (1 + across * 3));
    for (let y = 0, to = 0; y < down; y += 1) {
      to += 1;
      for (let x = 0; x < across; x += 1, to += 3) rows.writeUIntBE(screen.readUIntLE(at(x, y), 3), to, 3);
    }
    return png(across, down, rows);
  }

  colours(guest, [left, top, width, height]) {
    const picture = this.screen(guest);
    const { across, down, at } = dotsIn(picture);
    const found = new Map();
    for (let y = top; y < Math.min(top + height, down); y += 1) {
      for (let x = left; x < Math.min(left + width, across); x += 1) {
        const colour = picture.readUIntLE(at(x, y), 3).toString(16).padStart(6, '0');
        found.set(colour, (found.get(colour) ?? 0) + 1);
      }
    }
    return found;
  }

  async stop() {
    this.run(this.guest, 'sync; (sleep 0.5; sudo shutdown -h now) > /dev/null 2>&1 &');
    const ended = await Promise.race([this.ended, sleep(SECONDS_TO_SHUT_DOWN * 1000, undefined, { ref: false })]);
    if (!ended) throw new Error("the VM didn't shut down");
    const [code, signal] = ended;
    if (code !== 0) throw new Error(`the VM didn't shut down cleanly: ${signal ?? `Tart ended with ${code}`}`);
    running.delete(this);
  }

  end() {
    running.delete(this);
    if (this.tart?.pid && this.tart.exitCode === null && this.tart.signalCode === null) {
      this.tart.kill('SIGKILL');
      const end = Date.now() + SECONDS_TO_END * 1000;
      while (!isOver(this.tart.pid)) {
        if (Date.now() > end) throw new Error(`Tart runs on as ${this.tart.pid}, so ${this.name} is still there`);
        pause(0.1);
      }
    }
    if (machines().includes(this.name)) remove(this.name);
  }
}
