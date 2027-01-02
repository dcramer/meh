import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { availableParallelism, homedir } from 'node:os';
import { dirname, relative, resolve } from 'node:path';
import { CHROME } from '../web/conversation/test/browser/installed.ts';
import { tellSkipped } from './skipped.mjs';
import { some, watched, whatIsnt, whatsStaged } from './staged.mjs';
import { takeTurn } from './turn.mjs';

const root = resolve(import.meta.dirname, '..');
const APP = 'meh-app';
const PAGES = 'meh-pages';

const BUILT_INTO_NOTHING = [
  /^(\.agents|\.claude|\.githooks|\.github|android|brand|docs|ios|meh-identity|meh-public-artifacts|meh-webhook-relay|release-notes|rules|web\/site)\//,
  /^extensions\/[^/]+\/test\//,
  /^scripts\/(?!agents-for-tests|commands-for-tests|checks|keep-log|nextest|room-for-tests|group-for-tests|one-test|skipped|staged)/,
  /^[^/]+\.md$/,
  /^(\.gitignore|LICENSE|deny\.toml|sgconfig\.yml)$/,
];
const ALSO_READ_BY = [
  { files: /^agents\//, crates: ['mehd', 'meh-claude'] },
  { files: /^web\/conversation\//, crates: [APP, PAGES], browser: true },
  { files: /^web\/conversation\/(src\/proto\.ts|src\/frame\/limits\.ts|src\/frame\/tokens\.css|src\/frame\/pr-status\.ts|src\/pr-status\.ts|src\/live-status\.ts|src\/column\.css|src\/corners\.css|src\/buttons\.css|dev\/looks\.ts|test\/from-rust\.ts)$/, crates: ['meh-client'] },
  { files: /^scripts\/(pages\.sh|packages\.sh|packages-to-install\.mjs)$/, crates: [PAGES] },
  { files: /^brand\/icons\/engraved\//, crates: [APP, 'meh-phone'] },
  { files: /^crates\/meh-extensions\/(meh\.d\.ts|thread_activity\.d\.ts|plugin\.schema\.json|starter\/|examples\/)/, crates: ['mehd'] },
  { files: /^crates\/meh-extensions\/parts\.json$/, crates: [APP, 'meh-client-mock', 'meh-phone'] },
  { files: /^crates\/meh-extensions\/pages\.json$/, crates: ['meh-client-mock', 'meh-phone'], browser: true },
  { files: /^crates\/meh-extensions\/thread_activity\.d\.ts$/, crates: ['meh-client'] },
  { files: /^extensions\/[^/]+\/(?!test\/|native\/)/, crates: ['meh-bundle'] },
  { files: /^extensions\/[^/]+\/tools\.meh\//, crates: ['meh-extensions'] },
  { files: /^extensions\/graph\/(tools\.meh|test)\//, crates: ['mehd'] },
  { files: /^extensions\/[^/]+\/test\/main\.ts$/, crates: ['meh-extensions', 'meh-phone'] },
  { files: /^extensions\/(claude|codex|antigravity)\/plugin\.json$/, crates: ['meh-proto'] },
  { files: /^extensions\/(claude|codex|antigravity|github)\/icon\.svg$/, crates: [APP] },
  { files: /^docs\/adapters\.md$/, crates: ['mehd'] },
  { files: /^crates\/meh-pages\/(shown\.html|view\.html|looks\.json)$/, crates: ['mehd', 'meh-client'] },
  { files: /^crates\/meh-link\/src\/api\//, crates: ['mehd'] },
  { files: /^meh-webhook-relay\/wire\.json$/, crates: ['meh-gateway'] },
  { files: /^scripts\/install\.sh$/, crates: ['meh-desktop'] },
  { files: /^(scripts\/(version|oldest-macos)\.sh|crates\/meh-app\/macos\/Info\.plist)$/, crates: ['meh-version'] },
  { files: /^web\/conversation\/src\/model\/camera\.json$/, crates: ['meh-cards'] },
  { files: /^crates\/meh-proto\/src\/cards\.json$/, crates: [APP, PAGES], browser: true },
  { files: /^web\/site\/public\/oauth\//, crates: ['meh-gateway'] },
  { files: /^web\/site\/src\/content\/docs\/docs\/api\.mdx$/, crates: ['meh-gateway'] },
  { files: /^crates\/meh-gateway\/src\/workflows\/requests\.txt$/, crates: ['mehd'] },
  { files: /^web\/site\/src\/content\/docs\/docs\/extensions\/building\.mdx$/, crates: ['meh-extensions', 'mehd'], browser: true },
  { files: /^web\/site\/src\/content\/docs\/docs\/agent-tools\.mdx$/, crates: ['mehd'] },
  { files: /^web\/site\/src\/docs\/commands\.json$/, crates: ['mehd'] },
  { files: /^web\/site\/src\/docs\/tools\.json$/, crates: ['mehd'] },
  { files: /^(ios\/Meh\/|android\/app\/src\/main\/java\/tools\/meh\/phone\/)(Column|CornerRadius|Icons|Sizes|Theme)\.(swift|kt)$/, crates: ['meh-client'] },
  { files: /^(ios\/Meh\/|android\/app\/src\/main\/java\/tools\/meh\/phone\/)PhoneApi\.(swift|kt)$|^android\/app\/src\/test\/resources\/phone_api\//, crates: ['meh-phone-api'] },
  { files: /^(ios\/Meh\/Assets\.xcassets\/Icons\/|scripts\/phone-icons\.mjs$)/, crates: ['meh-phone'] },
];
const DECIDES_WHAT_A_MAC_LINKS =
  /^(Cargo\.(toml|lock)|crates\/[^/]+\/Cargo\.toml|extensions\/[^/]+\/native\/Cargo\.toml|\.cargo\/.+|rust-toolchain\.toml|mise\.(toml|lock)|scripts\/((mehd|mac-sign|symbols|built-in)\.sh|mac-frameworks\/.+))$/;

export const compilesAndroid = (changes) => !changes || changes.some((file) => /^(android\/|crates\/meh-phone(-api)?\/)/.test(file));

export const linksForAMac = (changes) => !changes || changes.some((file) => DECIDES_WHAT_A_MAC_LINKS.test(file));

const KEPT = resolve(process.env.XDG_CACHE_HOME || resolve(homedir(), '.cache'), 'meh-dev');
const LINKED_FOR_A_MAC = resolve(KEPT, 'linked-for-a-mac');
const TURN = resolve(KEPT, 'tests-turn');
const profilesIn = (manifest) => manifest.split(/^(?=\[)/m).filter((section) => section.startsWith('[profile.'));

export function whatAMacLinks(dependencies, folder, files) {
  const others = files.filter(([name]) => DECIDES_WHAT_A_MAC_LINKS.test(name) && !/(^|\/)Cargo\.(toml|lock)$/.test(name));
  const [, manifest] = files.find(([name]) => name === 'Cargo.toml');
  const all = [dependencies.replaceAll(folder, ''), profilesIn(manifest), others];
  return createHash('sha256').update(JSON.stringify(all)).digest('hex');
}

const TOUCHES_A_HARNESS = [
  /^agents\//,
  /^scripts\/(agents-for-tests\.sh|commands-for-tests\.mjs)$/,
  /^crates\/meh-acp\/src\//,
  /^crates\/meh-harness\/src\//,
  /^crates\/meh-daemon-common\/src\/(http_stream|mcp)(\.rs$|\/)/,
  /^crates\/meh-gateway\/src\/components\/connectors\/service_proxy(\.rs$|\/)/,
  /^crates\/mehd\/src\/(adapter|harness|install|worker\/actor\/(delivery|idle|recovery|session_probe|session_handoff))(\.rs$|\/)/,
  /^crates\/mehd\/src\/(commands|cli\/shim_exec|local_device\/commands)(\.rs$|\/)/,
  /^crates\/mehd\/tests\/all\/(adapted|harness|gateway\/(sentry|github|commanding))(\.rs$|\/)/,
  /^extensions\/((sentry|github|claude|codex|antigravity)\/plugin\.json$|pi\/|[^/]+\/native\/)/,
];
export const touchesAHarness = (changes) => !changes || changes.some((file) => TOUCHES_A_HARNESS.some((files) => files.test(file)));

export const testsOf = (extension) => {
  const folder = resolve(root, 'extensions', extension, 'test');
  return existsSync(folder) ? readdirSync(folder).filter((name) => name !== 'main.ts').map((name) => resolve(folder, name)) : [];
};
function readBy(file, found = new Set()) {
  for (const [, path] of readFileSync(file, 'utf8').matchAll(/['"](\.{1,2}\/[^'"\s]+)['"]/g)) {
    const read = resolve(dirname(file), path);
    if (found.has(read)) continue;
    found.add(read);
    if (/\.(mjs|js|ts)$/.test(read) && existsSync(read)) readBy(read, found);
  }
  return found;
}

export function extensionsToTest(changes, harnesses) {
  const isTouched = (name) => {
    const reads = testsOf(name).flatMap((test) => [...readBy(test)].map((file) => relative(root, file)));
    return changes.some((file) => file.startsWith(`extensions/${name}/`) || reads.includes(file)) || (harnesses && reads.some((file) => file.startsWith('agents/')));
  };
  return readdirSync(resolve(root, 'extensions')).filter((name) => testsOf(name).length && (!changes || isTouched(name)));
}

const NATIVE = /^extensions\/([^/]+)\/native\//;
const natives = () => readdirSync(resolve(root, 'extensions')).filter((name) => existsSync(resolve(root, 'extensions', name, 'native')));
const folders = () => new Map([...readdirSync(resolve(root, 'crates')).map((name) => [name, `crates/${name}`]), ...natives().map((name) => [`meh-${name}`, `extensions/${name}/native`])]);
export const cratesHere = () => [...folders().keys()];
export const folderOf = (crate) => resolve(root, folders().get(crate));

export function changedBy(changes, crates) {
  const everything = { crates: new Set(crates), browser: true };
  if (!changes) return everything;
  const changed = new Set();
  let browser = false;
  for (const file of changes) {
    const readers = ALSO_READ_BY.filter(({ files }) => files.test(file));
    for (const reader of readers) {
      reader.crates.forEach((name) => changed.add(name));
      browser ||= reader.browser ?? false;
    }
    const own = file.match(/^crates\/([^/]+)\//)?.[1] ?? `meh-${file.match(NATIVE)?.[1]}`;
    if (crates.includes(own)) changed.add(own);
    else if (!readers.length && !BUILT_INTO_NOTHING.some((files) => files.test(file))) return everything;
  }
  return { crates: changed, browser };
}

export const inTree = (tree, crates) => crates.filter((name) => tree.split('\n').some((line) => line.startsWith(`${name} v`)));

export const andWhatUsesThem = (crates) => [...crates].map((name) => `rdeps(=${name})`).join(' | ');

const running = new Set();
let stopping = false;
let turn;

function stopAll() {
  stopping = true;
  for (const child of running) {
    try {
      process.kill(-child.pid);
    } catch (error) {
      if (error.code !== 'ESRCH') throw error;
    }
  }
}

class Failed extends Error {}
class Edited extends Failed {}

async function run(name, command, env = {}) {
  if (stopping) throw new Failed(name);
  const began = Date.now();
  const childEnv = { ...process.env };
  for (const [key, value] of Object.entries(env)) {
    if (value === undefined) delete childEnv[key];
    else childEnv[key] = value;
  }
  const child = spawn(command[0], command.slice(1), { cwd: root, detached: true, stdio: ['ignore', 'pipe', 'pipe'], env: childEnv });
  if (child.pid) {
    running.add(child);
    turn?.began(child.pid);
  }
  let all = '';
  let said = '';
  child.stdout.setEncoding('utf8').on('data', (data) => {
    all += data;
    said += data;
  });
  child.stderr.on('data', (data) => (all += data));
  const ended = await new Promise((done) => {
    child.on('error', (error) => done(error.message));
    child.on('close', (code, signal) => done(code === 0 ? '' : (signal ?? `exit code ${code}`)));
  });
  running.delete(child);
  if (child.pid) turn?.ended(child.pid);
  if (stopping) throw new Failed(name);
  if (ended) {
    stopAll();
    const shownEnv = Object.entries(env).filter(([, value]) => value !== undefined).map((it) => it.join('='));
    console.log(`\n${all}\nfailed: ${name}, ${ended}\n> ${[...shownEnv, ...command].join(' ')}`);
    throw new Failed(name);
  }
  console.log(`  ok  ${name}  ${((Date.now() - began) / 1000).toFixed(1)} s`);
  return said;
}

async function inTurn(tests) {
  const next = takeTurn(TURN, root, (who) => console.log(`waiting for the tests of ${who || 'another worktree'}`));
  running.add(next.holder);
  try {
    await next.comes.catch((error) => {
      if (!stopping) console.log(`failed: waiting for its turn, ${error.message}`);
      throw new Failed('its turn');
    });
    running.delete(next.holder);
    turn = next;
    await tests();
  } finally {
    running.delete(next.holder);
    turn = undefined;
    next.over();
  }
}

const together = async (jobs) => {
  const ends = await Promise.allSettled(jobs);
  const wrong = ends.find(({ status, reason }) => status === 'rejected' && !(reason instanceof Failed)) ?? ends.find(({ status }) => status === 'rejected');
  if (wrong) throw wrong.reason;
};

const FULL_FORMAT = /(^|\/)Cargo\.toml$|^rust-toolchain\.toml$|^\.?rustfmt\.toml$/;
const FULL_RULES = /^sgconfig\.yml$|^rules\//;
const CONVERSATION_CHECK = /^(web\/conversation\/|crates\/meh-pages\/(view|shown)\.html$|crates\/meh-extensions\/meh\.d\.ts$|crates\/meh-proto\/(src|tests)\/cards\.json$|scripts\/(pages|packages)\.sh$|scripts\/packages-to-install\.mjs$)/;
const EXTENSION_TYPES_CHECK = /^(crates\/meh-extensions\/(tsconfig.*\.json|meh\.d\.ts|thread_activity\.d\.ts|types\.test\.ts|starter\/|examples\/|api\/)|extensions\/.*\.ts$|web\/conversation\/package(-lock)?\.json$)/;
const ICONS_CHECK = /^(scripts\/draw-icons\.mjs$|\.agents\/skills\/draw-icon\/engrave\.mjs$|brand\/icons\/|web\/conversation\/src\/(frame\/)?icons\.ts$)/;
const SITE_CHECK = /^(web\/site\/|DESIGN\.md$|brand\/|ios\/(Meh\/Sizes\.swift|project\.yml)$|crates\/meh-app\/src\/(theme|motion)\.rs$|crates\/meh-client\/src\/empty_states\.rs$|web\/conversation\/dev\/looks\.ts$|scripts\/package\.sh$)/;
const HOSTED_SERVICES = [
  ['sign-in service', 'meh-identity'],
  ['public artifacts', 'meh-public-artifacts'],
  ['webhook relay', 'meh-webhook-relay'],
];
const LICENSES_CHECK = /(^|\/)(Cargo\.(toml|lock)|package(-lock)?\.json|Package\.resolved|build\.gradle(\.kts)?|libs\.versions\.toml|.*\.lockfile)$|^ios\/project\.yml$|^crates\/meh-client\/assets\/licenses\.json$|^scripts\/licenses\//;
const ALL_SCRIPTS_CHECK = /^(scripts\/|agents\/|\.githooks\/|\.github\/|mise\.(toml|lock)$|rust-toolchain\.toml$|Cargo\.(toml|lock)$|rules\/|sgconfig\.yml$|release-notes\/)/;
const MISE_TASK_CHECK = /(^\.node-version$|\.(md|sh|mjs|rs|swift)$)/;
const NODE_LINE_CHECK = /(^\.node-version$|^web\/(conversation|site)\/package\.json$)/;

const isRegularFile = (file) => lstatSync(resolve(root, file), { throwIfNoEntry: false })?.isFile() ?? false;

export function formatCommand(changes, hasFile = isRegularFile) {
  if (!changes || changes.some((file) => FULL_FORMAT.test(file))) return ['cargo', 'fmt', '--all', '--check'];
  const rust = changes.filter((file) => file.endsWith('.rs') && hasFile(file));
  if (!rust.length) return null;
  return ['rustfmt', '--edition', '2024', '--check', '--config', 'skip_children=true', '--', ...rust];
}

export function rulesCommand(changes, hasFile = isRegularFile) {
  const base = ['web/conversation/node_modules/.bin/ast-grep', 'scan', '--no-ignore', 'hidden'];
  if (!changes || changes.some((file) => FULL_RULES.test(file))) return base;
  const files = changes.filter((file) => hasFile(file));
  if (!files.length) return null;
  return [...base, '--', ...files];
}

export function scriptTestsFor(changes) {
  if (!changes || changes.some((file) => ALL_SCRIPTS_CHECK.test(file))) {
    return ['scripts/**/*.test.mjs', 'agents/claude.test.mjs'];
  }
  const tests = ['scripts/docs.test.mjs'];
  if (changes.some((file) => MISE_TASK_CHECK.test(file))) tests.push('scripts/mise.test.mjs');
  if (changes.some((file) => NODE_LINE_CHECK.test(file))) tests.push('scripts/node.test.mjs');
  if (changes.some((file) => /^(crates|extensions)\//.test(file))) tests.push('scripts/checks.test.mjs');
  if (changes.some((file) => /^(crates\/meh-extensions\/|extensions\/)/.test(file))) tests.push('scripts/interface.test.mjs');
  if (changes.some((file) => /^crates\/meh-extensions\//.test(file))) tests.push('scripts/asserts.test.mjs');
  if (changes.some((file) => /^(ios\/|android\/|crates\/meh-phone\/)/.test(file))) tests.push('scripts/phone-asks.test.mjs');
  if (changes.some((file) => /^(ios\/|android\/|brand\/icons\/)/.test(file))) tests.push('scripts/phone-icons.test.mjs');
  if (changes.some((file) => /^meh-(public-artifacts|webhook-relay)\//.test(file))) tests.push('scripts/access_token.test.mjs');
  if (changes.some((file) => /^ios\/project\.yml$/.test(file))) tests.push('scripts/mac-release.test.mjs');
  return tests;
}

export function quickCheckSpecs(changes, hasFile = isRegularFile) {
  const any = (pattern) => !changes || changes.some((file) => pattern.test(file));
  const hasDeleted = changes ? changes.some((file) => !hasFile(file)) : false;
  const format = formatCommand(changes, hasFile);
  const rules = rulesCommand(changes, hasFile);
  const scripts = scriptTestsFor(changes);
  const checkSite = hasDeleted || any(SITE_CHECK);
  return [
    ...(format ? [['format', format]] : []),
    ...(rules ? [['rules for code', rules]] : []),
    ...(any(CONVERSATION_CHECK) ? [['conversation types', ['npm', '--prefix', 'web/conversation', 'run', 'check']]] : []),
    ...(any(EXTENSION_TYPES_CHECK) ? [
      ['extension types', ['web/conversation/node_modules/.bin/tsc', '-p', 'crates/meh-extensions']],
      ['extension sandbox types', ['web/conversation/node_modules/.bin/tsc', '-p', 'crates/meh-extensions/tsconfig.main.json']],
    ] : []),
    ...(any(ICONS_CHECK) ? [['icons', ['node', 'scripts/draw-icons.mjs', '--check']]] : []),
    ...(any(CONVERSATION_CHECK) ? [['conversation', ['npm', '--prefix', 'web/conversation', 'test']]] : []),
    ...(checkSite ? [['site', ['npm', '--prefix', 'web/site', 'test']]] : []),
    ...HOSTED_SERVICES.filter(([, folder]) => any(new RegExp(`^${folder}/`))).map(([name, folder]) => [name, ['sh', '-ec', `scripts/packages.sh ${folder}; npm --prefix ${folder} run check; npm --prefix ${folder} test`]]),
    ['scripts', ['node', '--test', ...scripts]],
    ...(any(LICENSES_CHECK) ? [['licenses', ['node', 'scripts/licenses/licenses.mjs', '--check']]] : []),
  ];
}

const quickChecks = (changes) => quickCheckSpecs(changes).map(([name, command]) => run(name, command));

async function testExtension(name) {
  const said = await run(`the extension ${name}`, ['node', '--test', `extensions/${name}/test/*.test.mjs`]);
  const [, skipped] = said.match(/^\S+ skipped ([1-9]\d*)$/m) ?? [];
  if (skipped) console.log(`skipped ${skipped} of the tests of ${name}, which need a program that isn't here`);
}

const succeeds = (program, ...args) => {
  try {
    execFileSync(program, args, { cwd: root, stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
};

const has = (program) => succeeds('sh', '-c', 'command -v "$1"', 'sh', program);

const nextest = (part, ...args) => ['scripts/nextest.sh', part, '--all-targets', ...args];

export const LINT = 'cargo clippy --locked --workspace --all-targets';
const WINDOWS = ['--locked', '-p', APP, '--target', 'x86_64-pc-windows-gnu'];
const REFUSES_WARNINGS = { CARGO_BUILD_WARNINGS: 'deny' };

async function lintForWindows(crates) {
  if (!has('x86_64-w64-mingw32-gcc')) {
    console.log('skipped clippy for Windows, which needs x86_64-w64-mingw32-gcc');
    return;
  }
  const tree = await run('what the Windows app is built from', ['cargo', 'tree', ...WINDOWS, '-e', 'normal,build,dev', '--prefix', 'none']);
  if (inTree(tree, [...crates]).length) await run('clippy for Windows', ['cargo', 'clippy', ...WINDOWS, '--all-targets'], REFUSES_WARNINGS);
  else console.log('skipped clippy for Windows, since nothing its app is built from changed');
}

const ONLY_A_MAC_BUILDS = [APP, 'meh-app-web', 'meh-phone', 'meh-speech'];
export const lintedForAMac = (crates) => [...crates].filter((name) => !ONLY_A_MAC_BUILDS.includes(name));

async function lintForAMac(crates) {
  if (process.platform === 'darwin') return;
  if (!lintedForAMac(crates).length) {
    console.log('skipped clippy for a Mac, since only a Mac can build what changed');
    return;
  }
  if (!has('zig') || !has('cargo-zigbuild')) {
    console.log('skipped clippy for a Mac, which needs the tools in mise.toml');
    return;
  }
  const zig = execFileSync('sh', ['-c', 'command -v zig'], { encoding: 'utf8' }).trim();
  const without = ONLY_A_MAC_BUILDS.flatMap((name) => ['--exclude', name]);
  const lint = ['cargo-zigbuild', 'clippy', '--locked', '--workspace', ...without, '--all-targets', '--target', 'aarch64-apple-darwin'];
  await run('clippy for a Mac', lint, { ...REFUSES_WARNINGS, CARGO_ZIGBUILD_ZIG_PATH: zig });
}

const APPS = [APP, 'meh-app-web'];
export const partsOf = (crates, appTree) => [
  ...([...crates].some((name) => !APPS.includes(name)) ? ['rest'] : []),
  ...(inTree(appTree, [...crates]).length ? ['app'] : []),
];

const appTree = () => run('what the app is built from', ['cargo', 'tree', '--locked', '-p', APP, '-e', 'normal,build,dev', '--prefix', 'none']);

async function buildTests(crates, parts) {
  await run('clippy', LINT.split(' '), REFUSES_WARNINGS);
  const builds = async () => {
    for (const part of parts) await run(`tests of the ${part} built`, nextest(part, '--no-run'));
  };
  await together([
    builds(),
    lintForWindows(crates),
    lintForAMac(crates),
  ]);
}

async function compileAndroid() {
  const sdk = process.env.ANDROID_HOME || resolve(homedir(), 'Android/Sdk');
  if (!existsSync(resolve(sdk, 'platforms')) || !has('java')) {
    console.log('skipped compiling Android Kotlin, which needs the Android SDK and java');
    return;
  }
  await run('Android Kotlin', ['android/gradlew', '-p', 'android', ':app:testDebugUnitTest', '--console=plain'], { ANDROID_HOME: sdk, JAVA_HOME: undefined });
}

async function linkForAMac(changes) {
  if (!succeeds('zig', 'version') || !succeeds('rcodesign', '--version')) {
    console.log('skipped building mehd for a Mac, which needs the tools in mise.toml');
    return;
  }
  const dependencies = await run('what mehd uses on a Mac', ['cargo', 'tree', '--locked', '-p', 'mehd', '--target', 'aarch64-apple-darwin', '-e', 'normal,build,features', '--prefix', 'none']);
  const names = execFileSync('git', ['ls-files'], { cwd: root, encoding: 'utf8' }).split('\n').filter((name) => DECIDES_WHAT_A_MAC_LINKS.test(name));
  const links = whatAMacLinks(dependencies, root, names.map((name) => [name, readFileSync(resolve(root, name), 'utf8')]));
  const linked = () => (existsSync(LINKED_FOR_A_MAC) ? readFileSync(LINKED_FOR_A_MAC, 'utf8').split('\n').filter(Boolean) : []);
  if (changes && linked().includes(links)) {
    console.log('skipped building mehd for a Mac, which was linked with the same dependencies before');
    return;
  }
  await run('mehd for a Mac', ['scripts/mehd.sh', 'target/linked', 'darwin-arm64']);
  mkdirSync(dirname(LINKED_FOR_A_MAC), { recursive: true });
  writeFileSync(LINKED_FOR_A_MAC, [links, ...linked().filter((one) => one !== links)].slice(0, 20).join('\n'));
}

const AT_ONCE = Math.max(1, Math.floor(availableParallelism() / 2));
const COSTS_OR_MEASURES = '/(^|::)real(_github)?::|::how_fast$/';

async function testRust(parts, chosen) {
  const list = resolve(root, 'target/skipped-tests');
  mkdirSync(dirname(list), { recursive: true });
  rmSync(list, { force: true });
  try {
    for (const part of parts) await run(`Rust tests of the ${part}`, nextest(part, '--no-tests', 'pass', '--test-threads', `${AT_ONCE}`, ...chosen), { MEH_TESTS_SKIPPED_GO_IN: list });
  } finally {
    tellSkipped(list);
  }
}

async function check(changes, isStillThat = () => {}) {
  const { crates, browser } = changedBy(changes, cratesHere());
  const parts = crates.size ? partsOf(crates, await appTree()) : [];
  const android = compilesAndroid(changes);
  const mac = process.platform === 'linux' && linksForAMac(changes);
  const harnesses = process.platform === 'linux' && touchesAHarness(changes);
  await together([...(crates.size ? [buildTests(crates, parts)] : []), ...(android ? [compileAndroid()] : []), ...(harnesses ? [run('the real agents', ['scripts/agents-for-tests.sh'])] : []), ...(mac ? [linkForAMac(changes)] : []), ...quickChecks(changes)]);
  isStillThat();
  const which = andWhatUsesThem(crates);
  const chosen = harnesses ? ['--run-ignored', 'all', '-E', `(${which}) - test(${COSTS_OR_MEASURES})`] : ['-E', which];
  const tests = crates.size ? [() => testRust(parts, chosen)] : [];
  for (const name of extensionsToTest(changes, harnesses)) tests.push(() => testExtension(name));
  if (browser && succeeds(CHROME, '--version')) tests.push(() => run('conversation in a browser', ['npm', '--prefix', 'web/conversation', 'run', 'test:browser']));
  else if (browser) console.log('skipped the browser tests, which need a Chrome that starts. CHROME can say where it is');
  if (tests.length) await inTurn(() => together(tests.map((test) => test())));
  isStillThat();
  const left = [];
  if (!crates.size) left.push('Rust');
  if (!android) left.push('Android Kotlin');
  if (!browser) left.push('conversation in a browser');
  if (crates.size && !harnesses) left.push('the real agents');
  if (left.length) console.log(`not tested, since nothing in them changed: ${left.join(', ')}`);
}

async function onlyWhatsStaged() {
  const left = whatIsnt(root);
  if (left.length) {
    console.log(`this tests what's in the worktree, and these aren't staged:\n${some(left)}\nStage them, or take them out until it's done`);
    throw new Failed('not staged');
  }
  const changes = whatsStaged(root);
  if (!changes.length) console.log('nothing is staged, so this tests the last commit');
  console.log("don't edit until this is done: it tests what's in the worktree");
  const since = watched(root);
  const isStillThat = () => {
    const edited = since();
    if (edited.length) throw new Edited(`\nfailed: these changed meanwhile, so what ran isn't what's staged:\n${some(edited)}\nStage them, or take them out, and run it again`);
  };
  try {
    await check(changes.length ? changes : undefined, isStillThat);
  } finally {
    isStillThat();
  }
}

if (process.argv[1] === import.meta.filename) {
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
    process.on(signal, () => {
      stopAll();
      process.exitCode = 1;
    });
  }
  const checked = async () => (process.argv[2] === '--staged' ? onlyWhatsStaged() : check());
  await checked().catch((error) => {
    if (!(error instanceof Failed)) throw error;
    if (error instanceof Edited) console.log(error.message);
    process.exitCode = 1;
  });
}
