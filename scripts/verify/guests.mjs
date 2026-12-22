import { execFileSync, spawnSync } from 'node:child_process';
import { statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const IMAGE = 'meh-verify';
const MOST_SECONDS = 3600;
export const running = new Set();
export const KEPT = join(process.env.XDG_CACHE_HOME ?? join(homedir(), '.cache'), 'meh-dev/verify');
const here = import.meta.dirname;

const docker = (args, options = {}) => execFileSync('docker', args, { encoding: 'utf8', maxBuffer: 1 << 28, ...options });
export const quoted = (word) => `'${word.replaceAll("'", `'\\''`)}'`;

export const CERTIFY = `
umask 077
mkdir -p "$2"
cd "$2"
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=verify" -keyout ca.key -out ca.pem 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=meh.tools" -keyout site.key -out site.csr 2>/dev/null
printf "subjectAltName=DNS:meh.tools\\nbasicConstraints=critical,CA:FALSE\\nextendedKeyUsage=serverAuth\\n" > names
openssl x509 -req -in site.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 30 -extfile names -out site.pem 2>/dev/null
echo "$1" > offered
: > asked
`;

const START = `
mkdir -p /tmp/run
cp /kept/key /tmp/key
chmod 600 /tmp/key
`;

const QMP = `
const socket = require('node:net').connect('/tmp/run/' + process.argv[1] + '.qmp');
const commands = JSON.parse(process.argv[2]);
let text = '';
socket.on('data', (data) => {
  text += data;
  const lines = text.split('\\n');
  text = lines.pop();
  for (const line of lines) {
    const said = JSON.parse(line);
    if (said.error) { console.error(said.error.desc); process.exit(1); }
    if (said.QMP) socket.write('{"execute":"qmp_capabilities"}\\n');
    if ('return' in said) {
      const next = commands.shift();
      if (!next) process.exit(0);
      socket.write(JSON.stringify(next) + '\\n');
    }
  }
});
`;

export class Guests {
  constructor(name, releases, offered) {
    this.name = name;
    this.count = 0;
    this.ports = new Map();
    const user = `${process.getuid()}:${statSync('/dev/kvm').gid}`;
    docker(['run', '--detach', '--rm', '--init', '--name', name, '--network', 'none', '--cap-drop', 'ALL',
      '--security-opt', 'no-new-privileges', '--device', '/dev/kvm', '--user', user, '--env', 'HOME=/tmp',
      '--ulimit', 'nofile=65536:65536', '--memory', '10g', '--cpus', '8', '--volume', `${KEPT}:/kept:ro`, '--volume', `${releases}:/releases:ro`,
      '--volume', `${here}:/verify:ro`, IMAGE, 'sleep', `${MOST_SECONDS}`]);
    running.add(this);
    this.inside('sh', '-euc', CERTIFY, 'sh', offered, '/tmp/state');
    this.inside('sh', '-euc', START);
    docker(['exec', '--detach', name, 'node', '/verify/internet.mjs', '/releases', '/tmp/state']);
    docker(['exec', '--detach', name, 'node', '/verify/switch.mjs']);
    this.inside('sh', '-c', 'until bash -c ": > /dev/tcp/127.0.0.1/2300" 2> /dev/null; do sleep 0.1; done');
    docker(['exec', '--detach', name, 'qemu-system-x86_64', '-machine', 'none', '-display', 'none', '-monitor', 'none', '-serial', 'none',
      '-netdev', 'user,id=out,net=10.1.1.0/24,hostfwd=tcp:127.0.0.1:2201-10.1.1.15:22,hostfwd=tcp:127.0.0.1:2202-10.1.1.16:22',
      '-netdev', 'socket,id=wire,connect=127.0.0.1:2300', '-netdev', 'hubport,id=to-out,hubid=0,netdev=out', '-netdev', 'hubport,id=to-wire,hubid=0,netdev=wire']);
  }

  names() {
    return [...this.ports.keys()];
  }

  inside(...command) {
    return docker(['exec', '-i', this.name, ...command]);
  }

  internet(name, says) {
    this.inside('sh', '-c', 'printf %s "$2" > "/tmp/state/$1"', 'sh', name, says);
  }

  asked() {
    return this.inside('cat', '/tmp/state/asked').split('\n').filter(Boolean).map((line) => JSON.parse(line));
  }

  boot(guest, { image = 'linux', memory = '4G', cores = 4 } = {}) {
    const number = (this.count += 1);
    this.ports.set(guest, 2200 + number);
    this.inside('qemu-img', 'create', '-q', '-f', 'qcow2', '-F', 'qcow2', '-b', `/kept/${image}.qcow2`, `/tmp/run/${guest}.qcow2`);
    docker(['exec', '--detach', this.name, 'sh', '-c', 'exec "$@" > "/tmp/run/$0.log" 2>&1', guest,
      'qemu-system-x86_64', '-enable-kvm', '-cpu', 'host', '-smp', `${cores}`, '-m', memory, '-display', 'none',
      '-vga', 'none', '-device', 'virtio-vga,xres=1440,yres=900', '-device', 'virtio-tablet-pci', '-device', 'virtio-keyboard-pci',
      '-qmp', `unix:/tmp/run/${guest}.qmp,server=on,wait=off`, '-drive', `file=/tmp/run/${guest}.qcow2,if=virtio,cache=unsafe`,
      '-netdev', 'socket,id=card,connect=127.0.0.1:2300', '-device', `virtio-net-pci,netdev=card,mac=52:54:00:12:34:5${number}`]);
  }

  try(guest, script, { input, seconds = 60 } = {}) {
    const ssh = ['ssh', '-q', '-i', '/tmp/key', '-p', `${this.ports.get(guest)}`, '-o', 'StrictHostKeyChecking=no',
      '-o', 'UserKnownHostsFile=/dev/null', '-o', 'ConnectTimeout=3', '-o', 'BatchMode=yes', 'someone@127.0.0.1', `bash -lc ${quoted(script)}`];
    const ended = spawnSync('docker', ['exec', '-i', this.name, 'timeout', `${seconds}`, ...ssh], { input: input ?? '', encoding: 'utf8', maxBuffer: 1 << 28 });
    return { ok: ended.status === 0, code: ended.status, said: `${ended.stdout}${ended.stderr}`.trim(), out: ended.stdout.trim() };
  }

  run(guest, script, options) {
    const { ok, code, said, out } = this.try(guest, script, options);
    if (!ok) throw new Error(`${guest} ended with ${code}: ${script}\n${said}`);
    return out;
  }

  async until(guest, script, what, seconds = 60) {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const { ok, out, said } = this.try(guest, script, { seconds: 20 });
      if (ok) return out;
      if (Date.now() > end) throw new Error(`${what} didn't happen on ${guest} within ${seconds} seconds: ${said}`);
      await sleep(1000);
    }
  }

  qmp(guest, ...commands) {
    this.inside('node', '-e', QMP, guest, JSON.stringify(commands));
  }

  shot(guest, to) {
    this.qmp(guest, { execute: 'screendump', arguments: { filename: `/tmp/run/${guest}.png`, format: 'png' } });
    writeFileSync(to, docker(['exec', this.name, 'cat', `/tmp/run/${guest}.png`], { encoding: 'buffer' }));
  }

  colours(guest, [left, top, width, height]) {
    this.qmp(guest, { execute: 'screendump', arguments: { filename: `/tmp/run/${guest}.ppm`, format: 'ppm' } });
    const picture = docker(['exec', this.name, 'cat', `/tmp/run/${guest}.ppm`], { encoding: 'buffer' });
    const [header, across] = picture.toString('latin1', 0, 40).match(/^P6\s+(\d+)\s+\d+\s+255\s/);
    const found = new Map();
    for (let y = top; y < top + height; y += 1) {
      for (let x = left; x < left + width; x += 1) {
        const at = header.length + (y * Number(across) + x) * 3;
        const colour = picture.toString('hex', at, at + 3);
        found.set(colour, (found.get(colour) ?? 0) + 1);
      }
    }
    return found;
  }

  end() {
    running.delete(this);
    spawnSync('docker', ['rm', '--force', this.name], { stdio: 'ignore' });
  }
}

for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
  process.once(signal, () => {
    for (const guests of running) {
      try {
        guests.end();
      } catch (error) {
        console.error(error.message);
      }
    }
    process.exit(1);
  });
}
