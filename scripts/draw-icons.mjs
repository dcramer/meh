import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { engrave } from '../.agents/skills/draw-icon/engrave.mjs';

const EXTENSION_ICONS = [
  'arrow-up-right', 'asterisk', 'bot', 'check', 'chevron-down', 'chevron-right', 'circle-stop', 'copy', 'external-link',
  'file-text', 'folder', 'git-branch', 'git-merge', 'git-merge-conflict', 'git-pull-request', 'git-pull-request-arrow',
  'git-pull-request-closed', 'git-pull-request-draft', 'list-filter', 'locate-fixed', 'maximize', 'minus', 'pencil', 'play',
  'plus', 'refresh-cw', 'search', 'terminal', 'wrench', 'x',
];
const CONVERSATION_ICONS = [
  'arrow-down', 'arrow-left', 'arrow-left-right', 'arrow-right', 'arrow-up', 'audio-lines', 'box', 'check', 'chevron-left',
  'chevron-right', 'clock', 'copy', 'download', 'ellipsis', 'external-link', 'eye', 'eye-off', 'file', 'file-x', 'folder',
  'git-merge', 'git-merge-conflict', 'git-pull-request', 'git-pull-request-arrow', 'git-pull-request-closed',
  'git-pull-request-draft', 'globe', 'grip-vertical', 'image-off', 'info', 'key-round', 'laptop', 'layout-grid', 'list',
  'maximize-2', 'message-circle', 'message-square-plus', 'minus', 'monitor', 'mouse-pointer-2', 'panel-right', 'panel-top',
  'pause', 'pencil', 'play', 'plus', 'puzzle', 'reply', 'rotate-3d', 'server', 'smartphone', 'square', 'tag', 'target',
  'terminal', 'trash', 'unplug', 'volume-2', 'volume-x', 'x',
];

const NUMBER = /-?(?:\d+\.?\d*|\.\d+)/g;
const MOST_ROUNDING = 0.03;

const root = resolve(import.meta.dirname, '..');
const glyphs = readFileSync(join(root, 'crates/meh-link/src/icons.rs'), 'utf8').match(/const GLYPHS[^[]*\[&str\] = &\[([^\]]+)\]/)[1];
const GLYPHS = [...glyphs.matchAll(/"([^"]+)"/g)].map(([, name]) => name);
const [drawn, engraved] = ['drawn', 'engraved'].map((name) => join(root, 'brand/icons', name));
const svgs = (folder) => readdirSync(folder).filter((file) => file.endsWith('.svg'));
const icons = new Map(svgs(drawn).map((file) => [file.slice(0, -4), engrave(readFileSync(join(drawn, file), 'utf8'))]));

function table(names) {
  const paths = names.map((name) => `  ${JSON.stringify(name)}: ${JSON.stringify(icons.get(name).match(/ d="([^"]+)"/)[1])},\n`);
  return `export const ICONS = {\n${paths.join('')}} as const;\n\nexport type IconName = keyof typeof ICONS;\n`;
}

function isSameDrawing(before, after) {
  const [a, b] = [before, after].map((text) => ({ shape: text.replaceAll(NUMBER, '').replaceAll(' ', ''), at: text.match(NUMBER) ?? [] }));
  return a.shape === b.shape && a.at.length === b.at.length && a.at.every((n, i) => Math.abs(n - b.at[i]) < MOST_ROUNDING);
}

const outputs = new Map([...icons].map(([name, svg]) => [join(engraved, name + '.svg'), svg]));
outputs.set(join(root, 'web/conversation/src/frame/icons.ts'), table(EXTENSION_ICONS));
outputs.set(join(root, 'web/conversation/src/icons.ts'), table([...new Set([...CONVERSATION_ICONS, ...GLYPHS])].sort()));

mkdirSync(engraved, { recursive: true });
const removed = svgs(engraved).map((file) => join(engraved, file)).filter((file) => !outputs.has(file));
const isCurrent = ([file, text]) => existsSync(file) && isSameDrawing(readFileSync(file, 'utf8'), text);
const changed = [...outputs].filter((output) => !isCurrent(output));
if (process.argv.includes('--check')) {
  const stale = [...removed, ...changed.map(([file]) => file)];
  if (stale.length) {
    console.error(`Out of date: ${stale.join(', ')}. node scripts/draw-icons.mjs writes them`);
    process.exit(1);
  }
} else {
  for (const file of removed) rmSync(file);
  for (const [file, text] of changed) writeFileSync(file, text);
}
