import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import test from 'node:test';
import { andWhatUsesThem, changedBy, compilesAndroid, cratesHere, extensionsToTest, folderOf, formatCommand, inTree, LINT, lintedForAMac, linksForAMac, partsOf, quickCheckSpecs, rulesCommand, scriptTestsFor, touchesAHarness, whatAMacLinks } from './checks.mjs';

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
  for (const folder of crates) {
    const manifest = readFileSync(join(folderOf(folder), 'Cargo.toml'), 'utf8');
    const [, about] = manifest.match(/^\[package\]\n([^[]*)/m);
    assert.equal(about.match(/^name = "(.*)"$/m)[1], folder);
    assert.match(about, /^publish = false$/m, folder);
    assert.match(manifest, /^\[lints\]\nworkspace = true$/m, folder);
  }
});

test('words build nothing', () => {
  assert.deepEqual(tested('README.md', 'docs/architecture.md', 'release-notes/0.4.0.md', 'web/site/src/content/docs/docs/pairing.mdx', 'meh-public-artifacts/src/service.ts', 'meh-identity/src/service.ts', 'meh-webhook-relay/src/service.ts', 'scripts/look/look.mjs', 'ios/Meh/MehApp.swift', 'android/app/src/main/java/tools/meh/phone/Shell.kt'), []);
  assert.deepEqual(tested('ios/Meh/Theme.swift'), ['meh-client']);
  assert.deepEqual(tested('android/app/src/main/java/tools/meh/phone/Theme.kt'), ['meh-client']);
  assert.deepEqual(tested('android/app/src/main/java/tools/meh/phone/Column.kt'), ['meh-client']);
});

test('Android Kotlin compiles when Android or meh-phone changes, or nobody says what did', () => {
  assert.ok(compilesAndroid(undefined));
  assert.ok(compilesAndroid(['android/app/src/main/java/tools/meh/phone/Shell.kt']));
  assert.ok(compilesAndroid(['crates/meh-phone/src/phone.rs']));
  assert.ok(!compilesAndroid(['README.md', 'crates/mehd/src/daemon.rs', 'ios/Meh/Shell.swift']));
});

test('staged format checks only staged Rust files unless build configuration changed', () => {
  const always = () => true;
  assert.deepEqual(formatCommand(undefined, always), ['cargo', 'fmt', '--all', '--check']);
  assert.deepEqual(formatCommand(['Cargo.toml', 'crates/meh-version/src/lib.rs'], always), ['cargo', 'fmt', '--all', '--check']);
  assert.equal(formatCommand(['README.md', 'scripts/checks.mjs'], always), null);
  assert.equal(formatCommand(['crates/meh-version/src/deleted.rs'], () => false), null);
  assert.deepEqual(
    formatCommand(['README.md', 'crates/meh-version/src/lib.rs'], always),
    ['rustfmt', '--edition', '2024', '--check', '--config', 'skip_children=true', '--', 'crates/meh-version/src/lib.rs'],
  );
});

test('staged quick checks scope rules, types, site, licenses, and script tests to what changed', () => {
  const always = () => true;
  const names = (changes, hasFile = always) => quickCheckSpecs(changes, hasFile).map(([name]) => name);
  assert.deepEqual(rulesCommand(['docs/architecture.md'], always), ['web/conversation/node_modules/.bin/ast-grep', 'scan', '--no-ignore', 'hidden', '--', 'docs/architecture.md']);
  assert.deepEqual(rulesCommand(['rules/no-comments.yml'], always), ['web/conversation/node_modules/.bin/ast-grep', 'scan', '--no-ignore', 'hidden']);
  assert.deepEqual(names(['docs/architecture.md']), ['rules for code', 'scripts']);
  assert.deepEqual(scriptTestsFor(['docs/architecture.md']), ['scripts/docs.test.mjs', 'scripts/mise.test.mjs']);
  assert.deepEqual(names(['crates/mehd/src/daemon.rs']), ['format', 'rules for code', 'scripts']);
  assert.deepEqual(scriptTestsFor(['crates/mehd/src/daemon.rs']), ['scripts/docs.test.mjs', 'scripts/mise.test.mjs', 'scripts/checks.test.mjs']);
  assert.deepEqual(names(['android/app/src/main/java/tools/meh/phone/Shell.kt']), ['rules for code', 'scripts']);
  assert.deepEqual(scriptTestsFor(['android/app/src/main/java/tools/meh/phone/Shell.kt']), ['scripts/docs.test.mjs', 'scripts/phone-asks.test.mjs', 'scripts/phone-icons.test.mjs']);
  assert.deepEqual(scriptTestsFor(['ios/Meh/ThreadScreen.swift']), ['scripts/docs.test.mjs', 'scripts/mise.test.mjs', 'scripts/phone-asks.test.mjs', 'scripts/phone-icons.test.mjs']);
  assert.deepEqual(scriptTestsFor(['.node-version']), ['scripts/docs.test.mjs', 'scripts/mise.test.mjs', 'scripts/node.test.mjs']);
  assert.deepEqual(scriptTestsFor(['ios/project.yml']), ['scripts/docs.test.mjs', 'scripts/phone-asks.test.mjs', 'scripts/phone-icons.test.mjs', 'scripts/mac-release.test.mjs']);
  assert.deepEqual(names(['meh-public-artifacts/vercel.json']), ['rules for code', 'public artifacts', 'scripts']);
  assert.deepEqual(names(['meh-identity/vercel.json']), ['rules for code', 'sign-in service', 'scripts']);
  assert.deepEqual(names(['meh-webhook-relay/vercel.json']), ['rules for code', 'webhook relay', 'scripts']);
  for (const service of ['meh-public-artifacts', 'meh-webhook-relay']) {
    assert.deepEqual(scriptTestsFor([`${service}/src/access_token.ts`]), ['scripts/docs.test.mjs', 'scripts/access_token.test.mjs']);
  }
  for (const file of ['crates/meh-pages/view.html', 'crates/meh-pages/shown.html', 'crates/meh-extensions/meh.d.ts', 'crates/meh-proto/tests/cards.json']) {
    assert.ok(names([file]).includes('conversation'), file);
  }
  for (const file of ['web/site/src/pages/index.astro', 'DESIGN.md', 'brand/ios/icon.png', 'ios/Meh/Sizes.swift', 'crates/meh-app/src/motion.rs', 'crates/meh-app/src/theme.rs', 'crates/meh-client/src/empty_states.rs', 'scripts/package.sh']) {
    assert.ok(names([file]).includes('site'), file);
  }
  assert.ok(names(['crates/mehd/src/deleted.rs'], () => false).includes('site'), 'deletions check site code links');
  assert.deepEqual(names(['extensions/sentry/tools.meh/main.ts']), ['rules for code', 'extension types', 'extension sandbox types', 'scripts']);
  assert.deepEqual(names(['ios/project.yml']), ['rules for code', 'site', 'scripts', 'licenses']);
  assert.equal(names(undefined).length, 13);
  assert.deepEqual(scriptTestsFor(['scripts/checks.mjs']), ['scripts/**/*.test.mjs', 'agents/claude.test.mjs']);
});

test('agents lint with what the checks do, so nothing is linted twice', () => {
  assert.ok(readFileSync(join(root, 'mise.toml'), 'utf8').includes(`[tasks.lint]\ndescription = "Lint all Rust"\nrun = "${LINT}"\n`));
  assert.ok(!LINT.includes('-D warnings'), 'refuse warnings with CARGO_BUILD_WARNINGS, not -D warnings');
});

test('workspace dependencies declare their features once, and no crate builds a staticlib by default', () => {
  const testOnly = new Set(['schema', 'test', 'test-util', 'typescript']);
  for (const folder of crates) {
    const manifest = readFileSync(join(folderOf(folder), 'Cargo.toml'), 'utf8');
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

test('the app is tested apart from the rest, which a release builds without it, and only what a change can affect', () => {
  const tree = 'meh-app v0.1.0 (/one/crates/meh-app)\nmeh-link v0.1.0 (/one/crates/meh-link)\nserde v1.0.0';
  assert.deepEqual(partsOf(['mehd'], tree), ['rest']);
  assert.deepEqual(partsOf(['meh-app'], tree), ['app']);
  assert.deepEqual(partsOf(['meh-link'], tree), ['rest', 'app']);
  assert.match(readFileSync(join(root, 'scripts/release-check.sh'), 'utf8'), / scripts\/nextest\.sh rest$/m);
});

test('what a Mac runs is linted for one, but for what only a Mac can build', () => {
  assert.deepEqual(crates.filter((name) => !lintedForAMac(crates).includes(name)).sort(), ['meh-app', 'meh-app-web', 'meh-phone', 'meh-speech']);
});

test('mehd is linked for a Mac when what that needs may have changed, or nobody says what did', () => {
  for (const file of ['Cargo.lock', 'crates/meh-link/Cargo.toml', 'rust-toolchain.toml', 'scripts/mehd.sh', 'scripts/mac-sign.sh', 'mise.toml', 'mise.lock', 'scripts/mac-frameworks/Security.tbd']) {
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
  for (const file of ['agents/claude.mjs', 'crates/meh-acp/src/lib.rs', 'crates/mehd/src/adapter.rs', 'crates/mehd/src/adapter/agents.rs', 'crates/mehd/src/harness/adapted.rs', 'crates/meh-harness/src/rpc.rs', 'extensions/codex/native/src/session.rs', 'crates/mehd/src/worker/actor/session_probe.rs', 'crates/mehd/src/worker/actor/idle.rs', 'crates/meh-gateway/src/components/connectors/service_proxy.rs', 'crates/meh-daemon-common/src/mcp.rs', 'crates/mehd/tests/all/harness/mind.rs', 'crates/mehd/tests/all/adapted.rs', 'extensions/pi/session.mjs']) {
    assert.ok(existsSync(join(root, file)) && touchesAHarness(['README.md', file]), file);
  }
  assert.ok(touchesAHarness(undefined));
  assert.ok(!touchesAHarness(['crates/meh-gateway/src/lib.rs', 'crates/mehd/src/worker/actor.rs', 'crates/mehd/tests/all/moving.rs', 'web/conversation/src/turns.ts']));
});

test('an extension is packed again when it changes, and tested when it or what its tests read does', () => {
  assert.deepEqual(tested('extensions/browser/server.mjs'), ['meh-bundle']);
  assert.deepEqual(tested('extensions/browser/test/server.test.mjs'), []);
  assert.deepEqual(tested('extensions/codex/native/src/session.rs'), ['meh-codex']);
  assert.deepEqual(tested('extensions/codex/plugin.json'), ['meh-bundle', 'meh-proto']);
  assert.deepEqual(tested('extensions/github/icon.svg'), ['meh-app', 'meh-bundle']);
  assert.deepEqual(extensionsToTest(['extensions/browser/test/server.test.mjs', 'extensions/graph/plugin.json'], false), ['browser']);
  assert.deepEqual(tested('extensions/files/test/main.ts'), ['meh-extensions', 'meh-phone'], 'its views are tested where they are drawn');
  assert.deepEqual(tested('scripts/phone-icons.mjs'), ['meh-phone']);
  assert.deepEqual(tested('extensions/graph/tools.meh/view.ts'), ['meh-bundle', 'meh-extensions', 'mehd']);
  assert.ok(!extensionsToTest(['extensions/files/test/main.ts'], false).includes('files'));
  assert.deepEqual(extensionsToTest(['agents/claude.mjs'], true), ['pi'], 'also when what they read changes');
  assert.ok(extensionsToTest(undefined, false).includes('blender'));
});

const filesIn = (folder) => readdirSync(join(root, folder), { recursive: true, withFileTypes: true }).filter((file) => file.isFile()).map((file) => relative(root, join(file.parentPath, file.name)));

test('meh reads its extensions only from the bundle, as it would read anybody else\'s', () => {
  const said = (file) => readFileSync(join(root, file), 'utf8');
  const reads = filesIn('crates').filter((file) => file.endsWith('.rs') && /(\.\.|crates)\/extensions\/(?![^/"]+\/test\/)/.test(said(file)));
  const BUILT_IN = 'crates/meh-proto/src/profile/built_in.rs';
  const LOGOS = 'crates/meh-app/src/logos.rs';
  assert.deepEqual(reads.sort(), [LOGOS, 'crates/meh-bundle/src/lib.rs', BUILT_IN]);
  const drawn = [...said(LOGOS).matchAll(/ from "([^"]+)"/g)].map(([, name]) => name);
  assert.deepEqual(drawn.sort(), ['antigravity', 'claude', 'codex', 'github'], 'the app only draws those it shows before there is a gateway');
  const its = [...said(BUILT_IN).matchAll(/extensions\/([^"]+)"/g)].map(([, file]) => file);
  assert.deepEqual(its.sort(), ['antigravity', 'claude', 'codex'].map((name) => `${name}/plugin.json`), 'the base only knows what the agents in meh say of themselves');
});

test('only the gateway has our extensions built in, and no app has the gateway', () => {
  const builtInto = (crate) => crates.filter((folder) => {
    const sections = readFileSync(join(folderOf(folder), 'Cargo.toml'), 'utf8').split(/^(?=\[)/m);
    return sections.some((section) => /^\[(.*\.)?(build-)?dependencies\]/.test(section) && new RegExp(`^${crate}\\b`, 'm').test(section));
  });
  assert.deepEqual(builtInto('meh-bundle').sort(), ['meh-gateway', 'mehd'], 'an app asks the gateway, and a test takes it from [dev-dependencies]');
  assert.deepEqual(builtInto('meh-gateway'), ['mehd']);
  assert.deepEqual(builtInto('mehd'), []);
});

test('every extension in the repository is one of ours, or an example', () => {
  const elsewhere = filesIn('crates').filter((file) => /(^|\/)plugin\.json$/.test(file) && !/^crates\/meh-extensions\/(examples|api)\//.test(file));
  assert.deepEqual(elsewhere, [], 'ours go in extensions/');
});

test('what a release says an extension can use never changes', () => {
  const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).split('\n').filter(Boolean);
  const [released] = git('tag', '--list', 'v*', '--sort=-version:refname').filter((tag) => /^v[0-9.]+$/.test(tag));
  if (!released) return;
  const inIt = git('ls-tree', '-r', '--name-only', released, 'crates/meh-extensions/api/');
  const folders = [...new Set(inIt.map((file) => file.split('/').slice(0, 4).join('/')))];
  const changed = folders.length ? [...git('diff', '--name-only', released, '--', ...folders), ...git('ls-files', '--others', '--exclude-standard', '--', ...folders)] : [];
  assert.deepEqual(changed, [], `they are in ${released}: raise API in crates/meh-proto/src/extension.rs, and add a folder for it`);
});

test('an extension uses nothing outside its folder, so it works on its own', () => {
  for (const file of filesIn('extensions').filter((file) => /\.(mjs|ts)$/.test(file) && !/^extensions\/[^/]+\/test\//.test(file))) {
    const [, name] = file.split('/');
    for (const [, path] of readFileSync(join(root, file), 'utf8').matchAll(/(?:from|import\()\s*['"](\.[^'"]+)['"]/g)) {
      assert.ok(relative(root, resolve(dirname(join(root, file)), path)).startsWith(`extensions/${name}/`), `${file} reads ${path}`);
    }
  }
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
  for (const file of ['Cargo.toml', 'Cargo.lock', '.cargo/config.toml', 'rust-toolchain.toml', 'mise.toml', 'scripts/checks.mjs', 'crates/gone/src/lib.rs', 'something/new']) {
    assert.deepEqual(tested('README.md', file), [...all, 'browser'], file);
  }
  assert.deepEqual([...changedBy(undefined, crates).crates].sort(), all);
});

test('a crate is tested when a file it reads from elsewhere changes', () => {
  let found = 0;
  for (const crate of all) {
    const folder = folderOf(crate);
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
