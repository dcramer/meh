import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import test from 'node:test';

const home = resolve(import.meta.dirname, '../crates/meh-extensions');
const tsc = resolve(home, '../../web/conversation/node_modules/.bin/tsc');
const TYPES = 'meh.d.ts';
const ALL_TYPES = [TYPES, 'thread_activity.d.ts'];
const now = ALL_TYPES.map((file) => readFileSync(join(home, file), 'utf8')).join('\n');

const WRITTEN = ['Samples'];
const NOBODY_READS = [/^( +export function extension.*\)): .*;$/gm, '$1: void;'];

const ONLY_IN_TYPES_TEST = now.split('\n').filter((line) => line.startsWith('    button(') && line.includes('ask?: undefined'));

const A_METHOD = /^( +)(\w+)(\??)((?:<.*?>)?\(.*\)): (.*);$/;
const INLINE_METHOD = /\{ (\w+)(\([^{}]*\)): ([^{}]*) \}\["\1"\]/g;

function strictly(text) {
  const all = [];
  let last;
  for (const line of text.replace(INLINE_METHOD, (_, name, takes, gives) => `(${takes} => ${gives})`).split('\n')) {
    const [, indent, name, optional, takes, gives] = line.match(A_METHOD) ?? [];
    if (name && name === last) all.push(all.pop().replace(/ };$/, `; ${takes}: ${gives} };`));
    else all.push(name ? `${indent}${name}${optional}: { ${takes}: ${gives} };` : line);
    last = name;
  }
  return all.join('\n');
}

function modules(text, version) {
  const names = [...text.matchAll(/^declare module "(.*)" \{$/gm)].map(([, name]) => name);
  const named = strictly(text).replace(...NOBODY_READS).replaceAll(/(module|from) "(meh(?:\/\w+)?)"/g, `$1 "${version}/$2"`);
  return { names: [...new Set(names)], text: named };
}

const TAKES_NO_TYPES = /^ {2}(?:export )?(?:type|interface) (\w+)(?!\w|<(?:const )?\w+(?: extends [^=>]*)?>)/gm;

function compares(then, version, older) {
  return then.names.flatMap((name, at) => {
    const blocks = then.text.split(`declare module "${older}/${name}" {`).slice(1);
    const types = blocks.flatMap((its) => [...its.slice(0, its.indexOf('\n}\n')).matchAll(TAKES_NO_TYPES)].map(([, its]) => its));
    return [
      `import * as then${at} from "${older}/${name}";`,
      `import * as now${at} from "${version}/${name}";`,
      `export const all${at}: typeof then${at} = now${at};`,
      ...types.map((its) => `export const ${its}${at}: Same<then${at}.${its}, now${at}.${its}> = true;`),
      ...types.map((its) => `export const keys${its}${at} = (its: Keys<then${at}.${its}>): Keys<now${at}.${its}> => its;`),
      ...types.map((its) => `export const needed${its}${at} = (its: Needed<now${at}.${its}> & Keys<then${at}.${its}>): Needed<then${at}.${its}> => its;`),
      ...types.filter((its) => WRITTEN.includes(its)).map((its) => `export const from${its}${at} = (its: then${at}.${its}): now${at}.${its} => its;`),
    ];
  }).concat('type Same<Then, Now> = [Now] extends [Then] ? true : [Then] extends [Now] ? true : false;\ntype Keys<Its> = Its extends unknown ? keyof Its : never;\ntype Needed<Its> = Its extends unknown ? { [Key in keyof Its]-?: {} extends Pick<Its, Key> ? never : Key }[keyof Its] : never;\n').join('\n');
}

function losses(t, older, newer) {
  const its = mkdtempSync(join(tmpdir(), 'meh-types-'));
  t.after(() => rmSync(its, { recursive: true }));
  const then = Object.entries(older).map(([number, text]) => [`then${number}`, modules(text, `then${number}`)]);
  for (const [name, { text }] of then) writeFileSync(join(its, `${name}.d.ts`), text);
  newer.forEach((text, at) => {
    writeFileSync(join(its, `now${at}.d.ts`), modules(text, `now${at}`).text);
    for (const [name, those] of then) writeFileSync(join(its, `${at}-${name}.ts`), compares(those, `now${at}`, name));
  });
  const compilerOptions = { target: 'ES2023', module: 'ESNext', moduleResolution: 'Bundler', lib: ['ES2023'], types: [], strict: true, noEmit: true };
  writeFileSync(join(its, 'tsconfig.json'), JSON.stringify({ compilerOptions, include: ['*.ts'] }));
  const { stdout } = spawnSync(tsc, ['-p', '.', '--pretty', 'false'], { cwd: its, encoding: 'utf8', maxBuffer: 1 << 28 });
  const said = stdout.split(/\n(?! )/).filter(Boolean);
  return newer.map((_, at) => said.filter((line) => line.startsWith(`${at}-`) || line.startsWith(`now${at}.`) || !/^(\d+-|now\d)/.test(line)));
}

function kept(number) {
  const files = readdirSync(join(home, 'api', number)).filter((file) => file.endsWith('.d.ts'));
  return files.map((file) => readFileSync(join(home, 'api', number, file), 'utf8')).join('\n');
}

test('what an extension could use before still fits', (t) => {
  const older = Object.fromEntries(readdirSync(join(home, 'api')).map((number) => [number, kept(number)]));
  assert.deepEqual(losses(t, older, [now]), [[]], 'an interface only grows');
});

test('each line that is taken from the types is noticed', (t) => {
  const lines = now.split('\n');
  const members = lines.flatMap((line, at) => (/^ {4}(readonly )?\w+(\??:|[?<(]).*;$/.test(line) || /^ {2}(export )?(type|function|interface) \w.*;$/.test(line) ? [at] : []));
  assert.ok(members.length > 100, `${members.length}`);
  const without = members.map((at) => lines.toSpliced(at, 1).join('\n'));
  const all = losses(t, { now }, without);
  const missed = members.filter((_, at) => all[at].length === 0).map((at) => lines[at]);
  assert.deepEqual(missed, ONLY_IN_TYPES_TEST);
});

test('a type that asks for more or gives less is noticed', (t) => {
  const changes = [
    ['    indent?: number;', '    indent: number;'],
    ['{ text: string; about?: T }', '{ text: string; about: T }'],
    ['{ label: string; initial?: string }', '{ label: string; initial: string }'],
    ['    diff(path: string): Promise<string>;', '    diff(path: string): Promise<string | null>;'],
    ['    diff(path: string): Promise<string>;', '    diff(path: string, more: number): Promise<string>;'],
    ['    send(text: string): Promise<void>;', '    send(text: "hello"): Promise<void>;'],
    ['    heading(text: string): View;', '    heading(text: string, level: number): View;'],
    ['    meter(label: string, percent: number): View;', '    meter(label: string, percent: 1 | 2): View;'],
    [' | "later"', ''],
    ['export type Samples = { panel?: Sample<ThreadInput>;', 'export type Samples = { panel: Sample<ThreadInput>;'],
  ];
  for (const [from] of changes) assert.ok(now.includes(from), from);
  const all = losses(t, { now }, changes.map(([from, to]) => now.replace(from, to)));
  assert.deepEqual(changes.filter((_, at) => all[at].length === 0), []);
});

test('a type that only takes more or gives more is fine', (t) => {
  const changes = [
    ['    indent?: number;', '    indent?: number;\n    color?: string;'],
    ['    readonly is_chat: boolean;', '    readonly is_chat: boolean;\n    readonly age: number;'],
    ['    heading(text: string): View;', '    heading(text: string, level?: number): View;\n    line(): View;'],
  ];
  const all = losses(t, { now }, changes.map(([from, to]) => now.replace(from, to)));
  assert.deepEqual(all, changes.map(() => []));
});

test('what a new extension starts from has all that its own tsconfig.json needs', (t) => {
  const its = mkdtempSync(join(tmpdir(), 'meh-starter-'));
  t.after(() => rmSync(its, { recursive: true }));
  cpSync(join(home, 'starter'), its, { recursive: true });
  for (const file of ALL_TYPES) copyFileSync(join(home, file), join(its, 'tools.meh', file));
  const { stdout, status } = spawnSync(tsc, ['-p', its], { encoding: 'utf8' });
  assert.deepEqual([stdout, status], ['', 0]);
});
