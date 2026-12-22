import { cpSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { png } from '../look/png.mjs';
import { WALLPAPER } from './home.mjs';
import { IMAGE, Macs, machines, tart } from './macs.mjs';

const here = import.meta.dirname;
const [from, node] = process.argv.slice(2);
const SECONDS_TO_SET_UP = 240;
const read = (name) => readFileSync(join(here, name));

const macs = new Macs('image', { from });
const work = mkdtempSync(join(tmpdir(), 'meh-verify-'));
try {
  await macs.boot('desk');
  macs.run('desk', 'cat > ~/receive.c && cc -O2 -o ~/receive ~/receive.c', { input: read('receive.c') });
  cpSync(node, join(work, 'node.tar.gz'));
  await macs.send('desk', work, ['node.tar.gz'], '/Users/admin/sent');
  macs.run('desk', 'cat > ~/screen.swift', { input: read('screen.swift') });
  macs.run('desk', 'cat > ~/internet.mjs', { input: read('internet.mjs') });
  const row = Buffer.concat([Buffer.alloc(1), Buffer.from(WALLPAPER, 'hex')]);
  macs.run('desk', 'cat > ~/wallpaper.png', { input: png(1, 1, row) });
  console.log(macs.run('desk', '/bin/bash -s', { input: read('mac-setup.sh'), seconds: SECONDS_TO_SET_UP }));
  await macs.stop();
  if (machines().includes(IMAGE)) tart(['delete', IMAGE]);
  tart(['rename', macs.name, IMAGE]);
} finally {
  rmSync(work, { recursive: true });
  macs.end();
}
