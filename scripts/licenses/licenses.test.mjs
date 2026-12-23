import assert from 'node:assert/strict';
import { test } from 'node:test';
import { gzipSync } from 'node:zlib';
import { androidPackages, differences, inPom, judge, notInLock, swiftPackages, topLevelFiles } from './licenses.mjs';
import { inWords, licensesToFollow, parseExpression } from './spdx.mjs';

const crate = (license) => ({ name: 'left-pad', license, installed_by_meh: false });

test('says a license the way people do', () => {
  assert.equal(inWords(parseExpression('MIT OR Apache-2.0')), 'MIT or Apache-2.0');
  assert.equal(inWords(parseExpression('(MIT OR Apache-2.0) AND Unicode-3.0')), '(MIT or Apache-2.0) and Unicode-3.0');
  assert.equal(inWords(parseExpression('Apache-2.0 WITH LLVM-exception')), 'Apache-2.0 with LLVM-exception');
});

test('reads the slash that old crates have for OR', () => {
  assert.deepEqual(parseExpression('MIT/Apache-2.0'), { any: ['MIT', 'Apache-2.0'] });
});

test('AND binds tighter than OR', () => {
  assert.deepEqual(parseExpression('MIT OR ISC AND Zlib'), { any: ['MIT', { all: ['ISC', 'Zlib'] }] });
});

test("refuses what isn't a license expression", () => {
  for (const text of ['', 'SEE LICENSE IN README.md', 'MIT OR', '(MIT', 'MIT)']) {
    assert.throws(() => parseExpression(text), /isn't a license expression/, text);
  }
});

test('one allowed license is enough where there is a choice, and all have to be where there is none', () => {
  assert.deepEqual(licensesToFollow(parseExpression('GPL-3.0 OR MIT'), ['MIT']), ['MIT']);
  assert.equal(licensesToFollow(parseExpression('GPL-3.0 AND MIT'), ['MIT']), null);
});

test('a package fails without a license, or with one that is not allowed', () => {
  assert.match(judge(crate('')).wrong, /doesn't say/);
  assert.match(judge(crate('GPL-3.0')).wrong, /isn't in scripts\/licenses\/allowed\.mjs/);
  assert.deepEqual(judge(crate('MIT OR GPL-3.0')), { words: 'MIT or GPL-3.0', ids: ['MIT'] });
});

test("something that isn't open source may only be installed, never be in meh", () => {
  const sdk = { name: '@anthropic-ai/claude-agent-sdk', license: 'SEE LICENSE IN README.md' };
  assert.equal(judge({ ...sdk, installed_by_meh: true }).words, "Anthropic's terms");
  assert.ok(judge({ ...sdk, installed_by_meh: false }).wrong);
});

test('the list is stale after a package comes, goes or changes its license', () => {
  const [one, two] = [
    { name: 'a', version: '1.0.0', license: 'MIT' },
    { name: 'b', version: '2.0.0', license: 'ISC' },
  ];
  assert.deepEqual(differences([one, two], [two, one]), []);
  assert.deepEqual(differences([one], [one, two]), ['+ b 2.0.0, ISC']);
  assert.deepEqual(differences([one], [{ ...one, license: 'ISC' }]), ['+ a 1.0.0, ISC', '- a 1.0.0, MIT']);
});

test('takes the Swift packages from the project, and one without a known license fails', () => {
  const project = 'packages:\n  Ear:\n    url: https://github.com/some/Ear\n    exactVersion: 1.2.3\n    traits: []\n  Eye:\n    url: https://github.com/some/Eye\n    exactVersion: 4.0.0\n';
  const [ear, eye] = swiftPackages(project, [{ name: 'Ear', license: 'MIT', files: { LICENSE: 'a' } }]);
  assert.deepEqual([ear.version, ear.from, judge(ear).words], ['1.2.3', 'https://github.com/some/Ear', 'MIT']);
  assert.match(judge(eye).wrong, /doesn't say/);
});

test('takes the Android packages from the lock file, once for each platform they are split into', () => {
  const lock = '# generated\nsome.eye:ui-android:1.0=debug\nsome.eye:ui:1.0=debug\nsome.eye:eye-bom:2.0=debug\nother:ear-jvm:3.0=debug\nempty=\n';
  const [ui, ear, ...more] = androidPackages(lock, { 'some.': 'MIT' });
  assert.deepEqual([ui.name, ui.version, judge(ui).words, more], ['some.eye:ui', '1.0', 'MIT', []]);
  assert.equal(ear.name, 'other:ear-jvm');
  assert.match(judge(ear).wrong, /doesn't say/);
});

test("reads a license from an Android package, or finds whose it has", () => {
  const its = inPom('<project><licenses><license><name>Apache 2.0</name></license></licenses><developers><developer><name>Eye</name></developer></developers></project>');
  assert.deepEqual([its.license, its.by, its.parent], ['Apache 2.0', ['Eye'], '']);
  const child = inPom('<project><parent><groupId>some</groupId><artifactId>all</artifactId><version>1</version></parent></project>');
  assert.deepEqual([child.license, child.by, child.parent], ['', [], { name: 'some:all', version: '1' }]);
});

test('finds the license at the top of an npm package, and not one further down', () => {
  const file = (path, text) => {
    const header = Buffer.alloc(512);
    header.write(path, 0);
    header.write(text.length.toString(8).padStart(11, '0'), 124);
    header.write('0', 156);
    return Buffer.concat([header, Buffer.from(text.padEnd(512, '\0'))]);
  };
  const packed = gzipSync(Buffer.concat([file('package/LICENSE', 'Yes'), file('package/lib/LICENSE', 'No'), Buffer.alloc(1024)]));
  assert.deepEqual(topLevelFiles(packed), { LICENSE: 'Yes' });
});

test('says when a library is asked for that the lock file lacks', () => {
  const build = 'dependencies {\n  implementation(platform("some:bom:1"))\n  implementation("some:ui")\n  implementation("some:ear:2.0")\n}\n';
  const lock = (ear) => `# made by Gradle\nsome:bom:1=release\nsome:ear:${ear}=release\nsome:ui:3=release\n`;
  assert.deepEqual(notInLock(build, lock('2.0')), []);
  assert.deepEqual(notInLock(build, lock('1.9')), ['some:ear:2.0']);
  assert.deepEqual(notInLock(build, 'some:ear:2.0=release\n'), ['some:bom:1', 'some:ui']);
});
