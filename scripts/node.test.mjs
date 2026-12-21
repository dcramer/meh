import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';
import { newest, wanted } from './node.mjs';

const NOW = Date.parse('2026-12-21');

test('everything that names a Node line names the one meh brings', () => {
  const read = (file) => readFileSync(resolve(import.meta.dirname, '..', file), 'utf8');
  const [line] = read('.node-version').split('.');
  const [conversation, site] = ['conversation', 'site'].map((page) => JSON.parse(read(`web/${page}/package.json`)));
  assert.equal(conversation.engines.node, `${line}.x`);
  assert.equal(site.engines.node, `${line}.x`);
  assert.ok(conversation.devDependencies['@types/node'].startsWith(`^${line}.`));
  assert.match(read('README.md'), new RegExp(`\\[Node ${line}\\]`));
});

test('Node stays on its line, and a new one waits three days unless it fixes security', () => {
  const releases = [
    { version: 'v26.2.0', date: '2026-12-01', security: false },
    { version: 'v24.9.0', date: '2026-12-20', security: false },
    { version: 'v24.8.1', date: '2026-12-10', security: false },
  ];
  assert.equal(newest(releases, '24', NOW), '24.8.1');
  assert.equal(newest(releases.map((release) => ({ ...release, security: true })), '24', NOW), '24.9.0');
  assert.throws(() => newest(releases, '2', NOW), /no Node 2/);
});

test('a Node that a bare Linux cannot start is refused', async (t) => {
  const folder = mkdtempSync(join(tmpdir(), 'meh-node-'));
  const files = new Map([['/index.json', JSON.stringify(['26.2.0', '24.8.1'].map((version) => ({ version: `v${version}`, date: '2026-12-01' })))]]);
  const offer = (version, needs) => {
    const sums = ['darwin-arm64', 'linux-x64', 'win-x64'].map((system) => {
      const name = `node-v${version}-${system}`;
      mkdirSync(join(folder, name, 'bin'), { recursive: true });
      writeFileSync(join(folder, name, 'bin/node'), `\0libc.so.6\0${needs}\0`);
      const archive = execFileSync('tar', ['-czf', '-', '-C', folder, name]);
      files.set(`/v${version}/${name}.tar.gz`, archive);
      return `${createHash('sha256').update(archive).digest('hex')}  ${name}.tar.gz`;
    });
    files.set(`/v${version}/SHASUMS256.txt`, `${sums.join('\n')}\n`);
    return sums;
  };
  offer('26.2.0', 'libatomic.so.1');
  const [mac, linux] = offer('24.8.1', 'libm.so.6');
  const server = createServer(({ url }, answer) => answer.writeHead(files.has(url) ? 200 : 404).end(files.get(url)));
  await new Promise((ready) => server.listen(0, '127.0.0.1', ready));
  t.after(() => {
    server.close();
    rmSync(folder, { recursive: true, force: true });
  });
  const from = { dist: `http://127.0.0.1:${server.address().port}`, now: NOW };

  assert.deepEqual(await wanted('24', from), { version: '24.8.1\n', sums: `${mac}\n${linux}\n` });
  await assert.rejects(wanted('26', from), /linux-x64\.tar\.gz needs libatomic/);
  files.set('/v24.8.1/node-v24.8.1-linux-x64.tar.gz', 'something else');
  await assert.rejects(wanted('24', from), /isn't the file its checksum is for/);
});
