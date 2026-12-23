import { execFileSync } from 'node:child_process';
import { createHash, createPublicKey, verify } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, relative } from 'node:path';
import { elf, machO, windows } from './programs.mjs';
import { APPS, MEHDS, OLDEST_CXX, OLDEST_GLIBC, OLDEST_MACOS, isNewer } from './release.mjs';

const [folder, version, keys, installer, signing, channel, nightlyKeys] = process.argv.slice(2);
const CLOCKS_DIFFER_BY = 3600;
const isNightly = channel === 'nightly';
const listOf = (some) => some.split(/\s+/).filter(Boolean);
const known = listOf(keys);
const ofNightlies = listOf(nightlyKeys);
const signers = isNightly ? ofNightlies : known;

const check = (name, does) => {
  try {
    console.log(JSON.stringify({ name, outcome: 'passed', why: does() ?? '' }));
  } catch (error) {
    console.log(JSON.stringify({ name, outcome: error.outcome ?? 'failed', why: error.message }));
  }
};
const isSo = (claim, otherwise) => {
  if (!claim) throw new Error(otherwise);
};
const blocked = (why) => Object.assign(new Error(why), { outcome: 'blocked' });

const at = (name) => join(folder, name);
const has = (name) => existsSync(at(name));
const read = (name) => {
  if (!has(name)) throw blocked(`there's no ${name}`);
  return readFileSync(at(name));
};
const sumOf = (bytes) => createHash('sha256').update(bytes).digest('hex');
const isSigned = (bytes, signature, by = signers) =>
  by.some((key) => verify('sha256', bytes, createPublicKey({ key: Buffer.from(key, 'base64'), format: 'der', type: 'spki' }), signature));

const filesIn = (from) => readdirSync(from, { withFileTypes: true }).flatMap((entry) => {
  const path = join(from, entry.name);
  if (entry.isDirectory()) return filesIn(path);
  return entry.isFile() ? [path] : [];
});
const unpack = (name) => {
  if (!has(name)) throw blocked(`there's no ${name}`);
  const to = mkdtempSync(join(tmpdir(), 'inside-'));
  const [program, ...args] = name.endsWith('.tar.gz') ? ['tar', '-xzf', at(name), '-C', to] : ['7z', 'x', '-y', '-bso0', '-bsp0', `-o${to}`, at(name)];
  execFileSync(program, args, { stdio: ['ignore', 'ignore', 'inherit'] });
  return new Map(filesIn(to).map((path) => [relative(to, path), path]));
};
const saysItsVersion = (bytes) => {
  const text = bytes.toString('latin1');
  const [numbers] = version.split('+');
  const other = [...text.matchAll(/\d+\.\d+\.\d+-dev\.\d+/g)].find(([its]) => !its.endsWith(numbers));
  isSo(!other, `it's a build between releases, ${other?.[0]}`);
  const said = text.match(new RegExp(`(?<![\\d./-])${version.replace(/[.+]/g, '\\$&')}(?![\\d.]*\\d)(?!\\.changed)`, 'g')) ?? [];
  isSo(said.length >= 3, `it doesn't say it's ${version}`);
};

const findsItsLibraries = (file, { loads, runPaths }) => {
  const lost = loads.filter((library) => !/^(\/usr\/lib\/|\/System\/Library\/)/.test(library) && !(library.startsWith('@rpath/') && runPaths.length));
  isSo(!lost.length, `${file} couldn't start: nothing says where ${lost.join(' and ')} is`);
};

const isSignedRelease = signing === 'signed';
const published = [...(isNightly ? [] : ['install']), 'release.txt', 'release.txt.sig'];
const others = ['build', 'notice', ...published];

check('Every file is there, and no other', () => {
  const all = [...MEHDS, ...APPS, ...(isSignedRelease ? published : [])];
  const missing = all.filter((name) => !has(name));
  const extra = readdirSync(folder).filter((name) => ![...all, ...others].includes(name));
  isSo(!missing.length, `missing: ${missing.join(', ')}`);
  isSo(!extra.length, `not in a release: ${extra.join(', ')}`);
});

for (const name of MEHDS) {
  check(`${name} is made for that computer`, () => {
    const bytes = read(name);
    const [, system, chip] = name.split('-');
    const its = system === 'linux' ? elf(bytes) : machO(bytes);
    isSo(its, `it isn't a program for ${system}`);
    isSo(its.chip === chip, `it's for ${its.chip}`);
    if (system === 'linux') return isSo(its.isStatic, 'it needs libraries of the system');
    findsItsLibraries(name, its);
    isSo(its.oldest && !isNewer(its.oldest, OLDEST_MACOS), `it needs macOS ${its.oldest?.join('.')}, and meh promises ${OLDEST_MACOS.join('.')}`);
    return `macOS ${its.oldest.join('.')} or newer`;
  });
  check(`${name} is ${version}`, () => saysItsVersion(read(name)));
  check(`${name} knows the keys of releases and nightlies`, () => {
    const bytes = read(name);
    isSo(known.length >= 2 && known.every((key) => bytes.includes(key)), "it doesn't have both release keys, so it couldn't update");
    isSo(ofNightlies.every((key) => bytes.includes(key)), "it doesn't have every nightly key, so it couldn't get nightlies");
  });
}

const PLACES = {
  linux: { app: 'meh/meh-app', speech: 'meh/speech/meh-speech', others: ['meh/meh.png'], mehd: (name) => `meh/${name}` },
  windows: { installs: /^(\$PLUGINSDIR\/|uninstall\.exe$)/, app: 'meh.exe', speech: 'speech/meh-speech.exe', others: ['WebView2Loader.dll'], mehd: (name) => name },
  mac: {
    root: /^(meh\/)?meh\.app\/Contents\//,
    app: 'MacOS/meh-app',
    speech: 'MacOS/speech/meh-speech',
    others: ['Info.plist', 'Resources/meh.icns', '_CodeSignature/CodeResources'],
    mehd: (name) => (name.includes('darwin') ? `MacOS/${name}` : `Resources/${name}`),
  },
};

for (const name of APPS) {
  const [, system, rest] = name.split('-');
  const chip = rest.split('.')[0];
  const places = PLACES[system];
  const programIn = { mac: machO, linux: elf, windows }[system];
  let inside;
  const files = () => (inside ??= system === 'mac'
    ? new Map([...unpack(name)].filter(([path]) => places.root.test(path)).map(([path, file]) => [path.replace(places.root, ''), file]))
    : unpack(name));
  const its = (place) => {
    isSo(files().has(place), `it has no ${place}`);
    return readFileSync(files().get(place));
  };
  const programs = () => {
    const mehds = MEHDS.map(places.mehd);
    const found = [...files()].filter(([place]) => !mehds.includes(place) && !places.installs?.test(place)).map(([place, file]) => [basename(place), programIn(readFileSync(file))]).filter(([, program]) => program);
    const strange = found.filter(([, program]) => program.chip !== chip);
    isSo(!strange.length, `not for ${chip}: ${strange.map(([file, program]) => `${file} (${program.chip})`).join(', ')}`);
    return found;
  };
  check(`${name} carries the mehds of this release, where the app looks`, () => {
    for (const mehd of MEHDS) isSo(sumOf(its(places.mehd(mehd))) === sumOf(read(mehd)), `its ${mehd} is another one`);
  });
  check(`${name} has the app, ${version}, with all it needs`, () => {
    const bytes = its(places.app);
    isSo(programIn(bytes)?.chip === chip && programIn(its(places.speech))?.chip === chip, `its programs aren't for ${chip}`);
    isSo(known.every((key) => bytes.includes(key)), "it doesn't know both release keys, so it couldn't update");
    isSo(ofNightlies.every((key) => bytes.includes(key)), "it doesn't know every nightly key, so it couldn't get nightlies");
    saysItsVersion(bytes);
    for (const other of places.others) its(other);
    return `${programs().length} programs and libraries for ${chip}`;
  });
  if (system === 'mac') {
    check(`${name} has programs that find their libraries`, () => {
      for (const [file, program] of programs()) findsItsLibraries(file, program);
    });
    check(`${name} asks for no newer macOS than meh promises`, () => {
      const wrong = programs().filter(([, { oldest }]) => !oldest || isNewer(oldest, OLDEST_MACOS));
      isSo(!wrong.length, wrong.map(([file, { oldest }]) => `${file} needs macOS ${oldest?.join('.')}`).join('; '));
      const plist = its('Info.plist').toString();
      const says = (key) => plist.match(new RegExp(`<key>${key}</key>\\s*<string>([^<]*)</string>`))?.[1];
      isSo(says('LSMinimumSystemVersion') === OLDEST_MACOS.join('.'), `Info.plist asks for macOS ${says('LSMinimumSystemVersion')}`);
      isSo(says('CFBundleShortVersionString') === version, `Info.plist says it's ${says('CFBundleShortVersionString')}`);
    });
  }
  if (system === 'linux') {
    check(`${name} asks for no newer glibc or C++ library than Ubuntu 22.04 has`, () => {
      const wrong = programs().filter(([, { glibc, cxx }]) => (glibc && isNewer(glibc, OLDEST_GLIBC)) || (cxx && isNewer(cxx, OLDEST_CXX)));
      isSo(!wrong.length, wrong.map(([file, { glibc, cxx }]) => `${file} needs glibc ${glibc?.join('.')} and GLIBCXX ${cxx?.join('.')}`).join('; '));
    });
  }
}

const signed = (name, does) => check(name, () => {
  if (!isSignedRelease) throw Object.assign(new Error("it isn't signed yet"), { outcome: 'not applicable' });
  return does();
});
signed('The list of files is signed and right', () => {
  const text = read('release.txt');
  isSo(isSigned(text, read('release.txt.sig')), "it isn't signed with a key that meh knows");
  const [first, ...lines] = text.toString().trim().split('\n');
  isSo(first === `mehd ${version}`, `it says it's ${first}`);
  const says = (what) => lines.filter((line) => line.startsWith(`${what} `)).map((line) => line.slice(what.length + 1));
  isSo(/^\d+$/.test(says('build').join()), "it doesn't say which build it is");
  isSo(says('for').join() === (channel === 'stable' ? 'production' : channel), `it's for ${says('for').join(' and ')}`);
  isSo(says('key').some((key) => known.includes(key)), 'it names no key that meh knows');
  const files = lines.filter((line) => line.includes('  '));
  const listed = new Map(files.map((line) => line.split('  ')).map(([sum, name, size]) => [name, { sum, size: Number(size) }]));
  const wanted = [...MEHDS, ...APPS].filter(has);
  isSo(listed.size === files.length && listed.size === wanted.length, `it lists ${listed.size} files, and there are ${wanted.length}`);
  for (const name of wanted) {
    const its = listed.get(name);
    isSo(its?.sum === sumOf(read(name)) && its.size === statSync(at(name)).size, `${name} isn't the one it lists`);
  }
});
if (!isNightly) signed('The install command is ours, and knows the key', () => {
  const [key] = read('install').toString().match(/(?<=^KEY=')[^']+/m) ?? [];
  isSo(known.includes(key), "its key isn't one that meh knows");
  isSo(isSigned(read('release.txt'), read('release.txt.sig'), [key]), "its key didn't sign this release");
  isSo(readFileSync(installer, 'utf8').replaceAll('@KEY@', key) === read('install').toString(), "it isn't scripts/install.sh");
});
signed('The notice is signed, and offers this version', () => {
  const lines = read('notice').toString().trimEnd().split('\n');
  const at = Number(lines[0].match(isNightly ? /^meh nightly (\d+)$/ : /^meh notice (\d+)$/)?.[1]);
  isSo(at, "it doesn't say when it was made");
  isSo(at <= Date.now() / 1000 + CLOCKS_DIFFER_BY, 'it was made in the future. Set the clock of the computer that signs');
  const signature = lines.pop().replace(/^signed /, '');
  isSo(isSigned(`${lines.join('\n')}\n`, Buffer.from(signature, 'base64')), "it isn't signed with a key that meh knows");
  const offers = lines.filter((line) => line.startsWith('version '));
  isSo(offers.length === 1 && offers[0] === `version ${version}`, `it offers ${offers.join(' and ')}`);
  const [build] = read('release.txt').toString().match(/^build \d+$/m) ?? [];
  isSo(build && lines.includes(build), `it doesn't say it's ${build}`);
});
