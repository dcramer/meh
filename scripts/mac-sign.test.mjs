import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';

const onAMac = process.platform === 'darwin';
const script = (name) => resolve(import.meta.dirname, name);
const path = (name) => spawnSync(script(name), { encoding: 'utf8' }).stdout?.trim();
const zig = onAMac ? '' : path('zig.sh');
const rcodesign = onAMac ? '' : path('rcodesign.sh');
const skip = onAMac || (zig && rcodesign) ? false : 'needs ./dev setup';

const said = (program, ...args) => {
  const { status, stdout, stderr } = spawnSync(program, args, { encoding: 'utf8' });
  assert.equal(status, 0, stderr);
  return stdout + stderr;
};
const signatureOf = (program) => {
  const all = onAMac ? said('codesign', '--display', '--verbose=4', '--requirements', '-', program) : said(rcodesign, 'print-signature-info', program);
  const find = (words) => all.match(words)?.[1];
  return onAMac
    ? { build: find(/^CDHash=(.+)$/m), designated: find(/^(?:# )?designated => (.+)$/m) }
    : { build: find(/slot: CodeDirectory[^]*?sha256: (.+)/), designated: find(/designated\(3\): 0: (.+);/) };
};

test('macOS sees every build as the same program, so what people allowed stays allowed', { skip }, async () => {
  const folder = await mkdtemp(join(tmpdir(), 'meh-mac-sign-'));
  try {
    const env = { ...process.env, MAC_IDENTITY: '' };
    const compiler = onAMac ? ['cc'] : [zig, 'cc', '-target', 'aarch64-macos'];
    for (const identifier of ['tools.meh.mehd', 'a.b.c']) {
      const builds = [];
      for (const code of [1, 2]) {
        const program = join(folder, `${identifier}-${code}`);
        await writeFile(`${program}.c`, `int main(void) { return ${code}; }\n`);
        execFileSync(compiler[0], [...compiler.slice(1), '-o', program, `${program}.c`], { env });
        execFileSync(script('mac-sign.sh'), [identifier, program], { env });
        builds.push(signatureOf(program));
      }
      const [one, next] = builds;
      assert.ok(one.build && one.build !== next.build);
      assert.equal(one.designated.replaceAll('"', ''), `identifier ${identifier}`);
      assert.equal(next.designated, one.designated);
    }
  } finally {
    await rm(folder, { recursive: true });
  }
});
