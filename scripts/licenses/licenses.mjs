import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { gunzipSync } from 'node:zlib';
import { ALLOWED, TERMS_OF_INSTALLED_PACKAGES } from './allowed.mjs';
import { inWords, licensesToFollow, parseExpression } from './spdx.mjs';

const root = resolve(import.meta.dirname, '../..');
const OUT = join(root, 'crates/meh-app/assets/licenses.json');
const STANDARD_TEXTS = join(import.meta.dirname, 'standard');

const RELEASE_TARGETS = [
  'x86_64-unknown-linux-gnu',
  'aarch64-unknown-linux-gnu',
  'x86_64-unknown-linux-musl',
  'aarch64-unknown-linux-musl',
  'x86_64-apple-darwin',
  'aarch64-apple-darwin',
  'x86_64-pc-windows-gnu',
];

const ENGINE = ['--manifest-path', join(root, 'crates/meh-extensions/engine/Cargo.toml')];
const ENGINE_TARGET = 'wasm32-wasip1';
const LICENSES_FURTHER_DOWN = { 'rquickjs-sys': ['quickjs/LICENSE'] };

const NPM_FOLDERS = [
  { folder: 'web/conversation', usedOnlyToBuild: ['@ast-grep/cli', '@types/node', '@types/three', 'esbuild', 'typescript'] },
  { folder: 'web/site', only: ['@fontsource/besley'] },
  { folder: 'agents', installedByMeh: true },
];

const COPIED_IN = [
  {
    name: '@lobehub/icons-static-svg',
    version: '1.107.0',
    license: 'MIT',
    resolved: 'https://registry.npmjs.org/@lobehub/icons-static-svg/-/icons-static-svg-1.107.0.tgz',
    integrity: 'sha512-eCcev8PGmtOMm67S/bzLHM/XH9XOMbdv5PW8h2gfpT7O81DbD+dz+91+I5P9YPS1HdLXViXFsHZH/jUBBvJNcA==',
  },
].map((it) => ({ ...it, kind: 'npm', installed_by_meh: false }));

const SWIFT_PACKAGES = [
  {
    name: 'FluidAudio',
    license: 'Apache-2.0 AND BSD-2-Clause',
    files: {
      LICENSE: 'c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4',
      'ThirdPartyLicenses/fastcluster-LICENSE.md': '67594dbe4a7477719c8160373e7767c2c319ef966a6042f76846a18af02cde0a',
    },
  },
];

const withoutColor = { ...process.env, CARGO_TERM_COLOR: 'never' };
const cargo = (...args) =>
  execFileSync('cargo', args, {
    cwd: root,
    env: withoutColor,
    encoding: 'utf8',
    maxBuffer: 1 << 28,
    stdio: ['ignore', 'pipe', 'inherit'],
  });

function cratesInReleases() {
  const targets = RELEASE_TARGETS.flatMap((target) => ['--target', target]);
  const listed = ['-e', 'normal', '--prefix', 'none', '-f', '{p}|{l}'];
  const ours = cargo('tree', '--locked', '-p', 'meh-app', '-p', 'mehd', '-p', 'meh-speech', ...listed, ...targets);
  const tree = ours + cargo('tree', '--locked', ...ENGINE, ...listed, '--target', ENGINE_TARGET);
  const found = new Map();
  for (const line of tree.split('\n')) {
    const [, name, version, more, license] = line.match(/^(\S+) v(\S+)([^|]*)\|(.*?)(?: \(\*\))?$/) ?? [];
    if (!name || more.includes('(/')) continue;
    found.set(`${name} ${version}`, { name, version, license, kind: 'rust', installed_by_meh: false });
  }
  return [...found.values()];
}

function npmPackages({ folder, usedOnlyToBuild = [], only, installedByMeh = false }) {
  const { packages } = JSON.parse(readFileSync(join(root, folder, 'package-lock.json'), 'utf8'));
  const { '': own, ...all } = packages;
  const at = (name) => all[`node_modules/${name}`];
  const wanted = new Set(only ?? Object.keys({ ...own.dependencies, ...own.devDependencies }).filter((name) => !usedOnlyToBuild.includes(name)));
  if (!installedByMeh) for (const name of wanted) Object.keys(at(name).dependencies ?? {}).forEach((needed) => wanted.add(needed));
  const kept = installedByMeh ? Object.keys(all) : [...wanted].map((name) => `node_modules/${name}`);
  return kept.map((path) => {
    const { version, license = '', resolved, integrity, os } = all[path];
    const name = path.split('node_modules/').at(-1);
    const partOf = os && Object.keys(all).find((other) => all[other].optionalDependencies?.[name]);
    return { name, version, license, kind: 'npm', installed_by_meh: installedByMeh, resolved, integrity, partOf: partOf?.split('node_modules/').at(-1) };
  });
}

export function swiftPackages(project, known = SWIFT_PACKAGES) {
  const listed = [...project.matchAll(/^  (\S+):\n    url: (https:\/\/github\.com\/\S+)\n    exactVersion: (\S+)$/gm)];
  return listed.map(([, name, from, version]) => {
    const { license = '', files = {} } = known.find((it) => it.name === name) ?? {};
    return { name, version, license, kind: 'swift', installed_by_meh: false, from, files };
  });
}

function everything() {
  const swift = swiftPackages(readFileSync(join(root, 'ios/project.yml'), 'utf8'));
  const all = [...cratesInReleases(), ...NPM_FOLDERS.flatMap(npmPackages), ...COPIED_IN, ...swift];
  const once = new Map(all.map((it) => [`${it.kind} ${it.name} ${it.version}`, it]));
  const order = new Intl.Collator('en', { numeric: true });
  return [...once.values()].sort((a, b) => order.compare(a.name, b.name) || order.compare(a.version, b.version));
}

export function judge({ name, license, installed_by_meh }) {
  const terms = Object.keys(TERMS_OF_INSTALLED_PACKAGES).find((start) => name.startsWith(start));
  if (terms && installed_by_meh) return { words: TERMS_OF_INSTALLED_PACKAGES[terms], ids: [] };
  if (!license) return { wrong: "doesn't say what its license is" };
  let tree;
  try {
    tree = parseExpression(license);
  } catch (error) {
    return { wrong: error.message };
  }
  const ids = licensesToFollow(tree, ALLOWED);
  return ids ? { words: inWords(tree), ids } : { wrong: `is under ${license}, which isn't in scripts/licenses/allowed.mjs` };
}

const isLicense = (file) =>
  /^(un|third-party-)?licen[cs]e|^(copying|copyright|notices?)\b/i.test(file) && !/\.(rs|m?[jt]s|json|html|toml|spdx)$/i.test(file);

const withoutLayoutDifferences = (text) =>
  text
    .replace(/^﻿/, '')
    .replace(/\r\n?/g, '\n')
    .replace(/[ \t\f]+$/gm, '')
    .replace(/\n{3,}/g, '\n\n')
    .replace(/^\n+|\n+$/g, '');

function cratesTexts() {
  const about = (target, ...more) => JSON.parse(cargo('metadata', '--locked', '--format-version', '1', '--filter-platform', target, ...more)).packages;
  const packages = [...RELEASE_TARGETS.flatMap((target) => about(target)), ...about(ENGINE_TARGET, ...ENGINE)];
  return new Map(
    packages.map(({ name, version, manifest_path, authors }) => {
      const folder = dirname(manifest_path);
      const files = readdirSync(folder)
        .filter(isLicense)
        .map((file) => join(folder, file))
        .flatMap((file) => (statSync(file).isDirectory() ? readdirSync(file).map((inside) => join(file, inside)) : file));
      files.push(...(LICENSES_FURTHER_DOWN[name] ?? []).map((file) => join(folder, file)));
      return [`${name} ${version}`, { texts: files.map((file) => readFileSync(file, 'utf8')), by: authors }];
    }),
  );
}

export function topLevelFiles(packed) {
  const tar = gunzipSync(packed);
  const files = {};
  for (let at = 0; at < tar.length && tar[at]; ) {
    const word = (from, length) => tar.toString('utf8', at + from, at + from + length).split('\0')[0];
    const [path, size, type] = [word(0, 100), parseInt(word(124, 12), 8), word(156, 1)];
    const [, name] = path.match(/^[^/]+\/([^/]+)$/) ?? [];
    if (name && !word(345, 155) && (type === '0' || !type)) files[name] = tar.toString('utf8', at + 512, at + 512 + size);
    at += 512 + Math.ceil(size / 512) * 512;
  }
  return files;
}

async function npmText({ name, resolved, integrity }) {
  const answer = await fetch(resolved);
  if (!answer.ok) throw new Error(`${resolved}: ${answer.status}`);
  const packed = Buffer.from(await answer.arrayBuffer());
  const [kind, sum] = integrity.split(' ')[0].split(/-(.*)/s);
  if (createHash(kind).update(packed).digest('base64') !== sum) throw new Error(`${name} isn't what the lockfile says`);
  const files = topLevelFiles(packed);
  const { author, contributors = [] } = JSON.parse(files['package.json']);
  const by = [author, ...contributors].filter(Boolean).map((who) => who.name ?? who);
  return { texts: Object.keys(files).filter(isLicense).map((file) => files[file]), by };
}

async function swiftText({ name, version, from, files }) {
  const texts = Object.entries(files).map(async ([file, sum]) => {
    const url = `${from.replace('//github.com/', '//raw.githubusercontent.com/')}/v${version}/${file}`;
    const answer = await fetch(url);
    if (!answer.ok) throw new Error(`${url}: ${answer.status}`);
    const text = await answer.text();
    if (createHash('sha256').update(text).digest('hex') !== sum) throw new Error(`${file} of ${name} has changed. Read it, then change its sum in SWIFT_PACKAGES`);
    return text;
  });
  return { texts: await Promise.all(texts), by: [] };
}

async function write(all) {
  const own = cratesTexts();
  const npm = all.filter((it) => it.kind === 'npm' && !it.partOf);
  for (let at = 0; at < npm.length; at += 10) {
    const some = npm.slice(at, at + 10);
    const said = await Promise.all(some.map(npmText));
    some.forEach(({ name, version }, one) => own.set(`npm ${name} ${version}`, said[one]));
  }
  for (const it of all.filter((it) => it.kind === 'swift')) own.set(`swift ${it.name} ${it.version}`, await swiftText(it));
  const texts = {};
  const keep = (text) => {
    const id = createHash('sha256').update(text).digest('hex').slice(0, 10);
    texts[id] = text;
    return id;
  };
  const packages = all.map((it) => {
    const { name, version, kind, installed_by_meh, partOf } = it;
    const whole = partOf ? all.find((other) => other.kind === kind && other.name === partOf) : it;
    const said = own.get(`${kind === 'rust' ? '' : `${kind} `}${whole.name} ${whole.version}`);
    const { words, ids } = judge(it);
    const found = [...new Set(said.texts.map(withoutLayoutDifferences).filter(Boolean))].sort((a, b) => a.length - b.length);
    const listed = { name, version, license: words, kind, installed_by_meh };
    if (found.length) return { ...listed, texts: found.map(keep) };
    const standard = ids.map((id) => {
      const file = join(STANDARD_TEXTS, `${id}.txt`);
      if (!existsSync(file)) throw new Error(`${name} has no license file, and ${relative(root, file)} doesn't exist. Get it from https://spdx.org/licenses/${id}.html`);
      return withoutLayoutDifferences(readFileSync(file, 'utf8'));
    });
    const by = said.by.map((who) => who.replace(/\s*[<(].*/, '')).filter(Boolean).join(', ');
    return { ...listed, standard_text: true, ...(by && { by }), texts: standard.sort((a, b) => a.length - b.length).map(keep) };
  });
  const lines = (all) => all.map((one) => `  ${one}`).join(',\n');
  const sorted = Object.keys(texts).sort();
  writeFileSync(
    OUT,
    `{\n"made_by": "scripts/licenses/licenses.mjs",\n"packages": [\n${lines(packages.map((it) => JSON.stringify(it)))}\n],\n"texts": {\n${lines(sorted.map((id) => `"${id}": ${JSON.stringify(texts[id])}`))}\n}\n}\n`,
  );
  const missing = packages.filter((it) => it.standard_text).length;
  console.log(`${relative(root, OUT)}: ${packages.length} packages, ${sorted.length} texts. ${missing} came without one`);
}

export function differences(listed, real) {
  const say = ({ name, version, license }) => `${name} ${version}, ${license}`;
  const [before, now] = [new Set(listed.map(say)), new Set(real.map(say))];
  return [...[...now].filter((it) => !before.has(it)).map((it) => `+ ${it}`), ...[...before].filter((it) => !now.has(it)).map((it) => `- ${it}`)];
}

if (process.argv[1] === import.meta.filename) {
  const all = everything();
  const wrong = all.map((it) => ({ ...it, ...judge(it) })).filter((it) => it.wrong);
  if (wrong.length) {
    for (const { name, version, wrong: why } of wrong) console.error(`${name} ${version} ${why}`);
    process.exit(1);
  }
  if (process.argv.includes('--check')) {
    const { packages } = JSON.parse(readFileSync(OUT, 'utf8'));
    const changes = differences(packages, all.map((it) => ({ ...it, license: judge(it).words })));
    if (changes.length) {
      console.error(`${changes.join('\n')}\n\n${relative(root, OUT)} is out of date. Run: node scripts/licenses/licenses.mjs`);
      process.exit(1);
    }
    console.log(`every license is listed and allowed: ${all.length} packages`);
  } else {
    await write(all);
  }
}
