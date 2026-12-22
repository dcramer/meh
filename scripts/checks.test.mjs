import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import test from 'node:test';
import { andWhatUsesThem, changedBy, cratesHere, inTree, LINT, linksForAMac, touchesAHarness, whatAMacLinks } from './checks.mjs';

const root = resolve(import.meta.dirname, '..');
const crates = cratesHere();
const all = [...crates].sort();
const tested = (...changes) => {
  const { crates: names, browser } = changedBy(changes, crates);
  return [...names].sort().concat(browser ? 'browser' : []);
};

test('a crate is tested with everything that uses it', () => {
  assert.deepEqual(tested('crates/meh-app/src/shell.rs'), ['meh-app']);
  assert.equal(andWhatUsesThem(['mehd', 'meh-link']), 'rdeps(=mehd) | rdeps(=meh-link)');
});

test('a crate has its folder\'s name, the shared lints, and is never published', () => {
  for (const folder of readdirSync(join(root, 'crates'))) {
    const manifest = readFileSync(join(root, 'crates', folder, 'Cargo.toml'), 'utf8');
    const [, about] = manifest.match(/^\[package\]\n([^[]*)/m);
    assert.equal(about.match(/^name = "(.*)"$/m)[1], folder);
    assert.match(about, /^publish = false$/m, folder);
    assert.match(manifest, /^\[lints\]\nworkspace = true$/m, folder);
  }
});

test('words build nothing', () => {
  assert.deepEqual(tested('README.md', 'docs/architecture.md', 'web/site/src/content/docs/docs/pairing.mdx', 'scripts/look/look.mjs', 'ios/Meh/MehApp.swift'), []);
});

test('agents lint with what the checks do, so nothing is linted twice', () => {
  assert.ok(readFileSync(join(root, 'AGENTS.md'), 'utf8').includes(`| Lint | \`${LINT}\` |`));
  assert.ok(!LINT.includes('-D warnings'), 'refuse warnings with CARGO_BUILD_WARNINGS, not -D warnings');
});

test('workspace dependencies declare their features once, and no crate builds a staticlib by default', () => {
  const testOnly = new Set(['test', 'test-util', 'typescript']);
  for (const folder of readdirSync(join(root, 'crates'))) {
    const manifest = readFileSync(join(root, 'crates', folder, 'Cargo.toml'), 'utf8');
    let section = '';
    for (const raw of manifest.split('\n')) {
      const line = raw.trim();
      if (line.startsWith('[')) {
        section = line;
        continue;
      }
      if (section === '[lib]') {
        assert.ok(!line.includes('"staticlib"'), `${folder} builds a staticlib on every workspace check; pass --crate-type staticlib from mobile build scripts instead`);
      }
      if (!line.includes('workspace = true') || !line.includes('features')) continue;
      const features = [...(line.match(/features\s*=\s*\[([^\]]*)\]/)?.[1] ?? '').matchAll(/"([^"]+)"/g)].map((m) => m[1]);
      if (section === '[dependencies]' && folder !== 'meh-testing') {
        assert.fail(`${folder} adds features (${features.join(', ')}) to a workspace dependency; declare them in root Cargo.toml or under a target cfg so builds share one feature graph`);
      }
      if (section === '[dev-dependencies]') {
        const extra = features.filter((feature) => !testOnly.has(feature));
        assert.deepEqual(extra, [], `${folder} adds non-test features (${extra.join(', ')}) in [dev-dependencies]; declare them in root Cargo.toml`);
      }
    }
  }
});

test('the Windows app is linted when a crate it is built from changed', () => {
  const tree = 'meh-app v0.1.0 (/one/crates/meh-app)\nmeh-link v0.1.0 (/one/crates/meh-link)\nserde v1.0.0\nmeh-link v0.1.0 (/one/crates/meh-link) (*)';
  assert.deepEqual(inTree(tree, ['mehd', 'meh-link', 'meh-app']), ['meh-link', 'meh-app']);
  assert.deepEqual(inTree(tree, ['mehd', 'meh-phone', 'meh']), []);
});

test('mehd is linked for a Mac when what that needs may have changed, or nobody says what did', () => {
  for (const file of ['Cargo.lock', 'crates/meh-link/Cargo.toml', 'rust-toolchain.toml', 'scripts/mehd.sh', 'scripts/mac-sign.sh', 'scripts/rcodesign.sh', 'scripts/mac-frameworks/Security.tbd']) {
    assert.ok(linksForAMac(['README.md', file]), file);
  }
  assert.ok(linksForAMac(undefined));
  assert.ok(!linksForAMac(['crates/mehd/src/daemon.rs', 'scripts/look/look.mjs']));
});

test('mehd is linked for a Mac again only when what it links differs, whichever worktree it was', () => {
  const manifest = '[workspace.dependencies]\nserde = "1"\n\n[profile.dev]\ndebug = false\n';
  const linked = ({ dependencies = 'mehd v0.1.0 (/one/crates/mehd)\nserde v1.0.0', folder = '/one', root = manifest, app = 'one', script = 'one' } = {}) =>
    whatAMacLinks(dependencies, folder, [['Cargo.toml', root], ['Cargo.lock', app], ['crates/meh-app/Cargo.toml', app], ['scripts/mehd.sh', script]]);

  assert.equal(linked({ app: 'two' }), linked());
  assert.equal(linked({ root: manifest.replace('serde = "1"', 'serde = "1"\ngpui = "1"') }), linked());
  assert.equal(linked({ dependencies: 'mehd v0.1.0 (/two/crates/mehd)\nserde v1.0.0', folder: '/two' }), linked());

  assert.notEqual(linked({ dependencies: 'mehd v0.1.0 (/one/crates/mehd)\nserde v1.0.1' }), linked());
  assert.notEqual(linked({ root: manifest.replace('false', 'true') }), linked());
  assert.notEqual(linked({ script: 'two' }), linked());
});

test('the real agents run when what meh does with them changes, or nobody says what did', () => {
  for (const file of ['agents/claude.mjs', 'crates/mehd/src/adapter.rs', 'crates/mehd/src/adapter/agents.rs', 'crates/mehd/src/harness/codex.rs', 'crates/mehd/src/worker/actor/asking.rs', 'crates/mehd/src/worker/actor/resting.rs', 'crates/mehd/tests/all/harness/mind.rs', 'crates/mehd/tests/all/adapted.rs', 'crates/meh-extensions/extensions/pi/session.mjs']) {
    assert.ok(existsSync(join(root, file)) && touchesAHarness(['README.md', file]), file);
  }
  assert.ok(touchesAHarness(undefined));
  assert.ok(!touchesAHarness(['crates/mehd/src/gateway.rs', 'crates/mehd/src/worker/actor.rs', 'crates/mehd/tests/all/moving.rs', 'web/conversation/src/turns.ts']));
});

test('the page is tested in a browser and in the app', () => {
  assert.deepEqual(tested('web/conversation/src/turns.ts'), ['meh-app', 'meh-pages', 'browser']);
  for (const written of ['src/proto.ts', 'src/pr-status.ts', 'src/column.css', 'test/from-rust.ts']) {
    assert.deepEqual(tested(`web/conversation/${written}`), ['meh-app', 'meh-client', 'meh-pages', 'browser']);
  }
  assert.deepEqual(tested('crates/meh-pages/shown.html'), ['meh-client', 'meh-pages', 'mehd']);
  assert.deepEqual(tested('scripts/packages.sh', 'scripts/packages-to-install.mjs'), ['meh-pages']);
});

test('everything is tested when it could be anything, or nobody says what changed', () => {
  for (const file of ['Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'rust-toolchain.toml', 'dev', 'scripts/checks.mjs', 'crates/gone/src/lib.rs', 'something/new']) {
    assert.deepEqual(tested('README.md', file), [...all, 'browser'], file);
  }
  assert.deepEqual([...changedBy(undefined, crates).crates].sort(), all);
});

test('a crate is tested when a file it reads from elsewhere changes', () => {
  let found = 0;
  for (const crate of all) {
    const folder = join(root, 'crates', crate);
    for (const name of readdirSync(folder, { recursive: true }).filter((file) => file.endsWith('.rs'))) {
      const file = join(folder, name);
      for (const [, path] of readFileSync(file, 'utf8').matchAll(/"((?:\.\.\/)+[^"\n]+)"/g)) {
        for (const read of [resolve(dirname(file), path), resolve(folder, path)]) {
          const from = relative(root, read);
          if (from.startsWith('..') || !existsSync(read) || !relative(folder, read).startsWith('..')) continue;
          found += 1;
          const isFolder = !/\.[a-z]+$/.test(from);
          assert.ok(tested(isFolder ? `${from}/any` : from).includes(crate), `${relative(root, file)} reads ${from}, so scripts/checks.mjs has to know`);
        }
      }
    }
  }
  assert.ok(found >= 6, `only found ${found}`);
});
