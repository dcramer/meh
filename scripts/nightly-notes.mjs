import { randomUUID } from 'node:crypto';
import { appendFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { commits } from './nightly-notes/commits.mjs';

const PARTS = { new: 'New', changed: 'Changed for you', fixed: 'Fixed' };
const MOST_LINES = 12;
const LONGEST_LINE = 300;
const HAS_A_LINK = /:\/\/|\bwww\.|\S@\S+\.\S/i;
const HAS_A_COMMIT = /\b(?!ed25519\b)(?=[a-f]*\d)(?=\d*[a-f])[0-9a-f]{7,40}\b/i;

function clean(text) {
  if (typeof text !== 'string') return null;
  const line = text.replace(/[\p{C}\p{Z}\s]+/gu, ' ').trim();
  return !line || line.length > LONGEST_LINE || HAS_A_LINK.test(line) || HAS_A_COMMIT.test(line) ? null : line;
}

function forGitHub(line) {
  return line
    .split(/(`[^`]+`)/)
    .map((part, at) => (at % 2 ? part : part.replace(/[\\`*_[\]<>~|&$]/g, '\\$&').replace(/@/g, '@\u200b').replace(/([\w.-])#/g, '$1\u200b#')))
    .join('')
    .replace(/^([-+#]|\d+(?=[.)]))/, '\u200b$1');
}

const list = (lines) => Object.fromEntries(Object.keys(PARTS).map((part) => [part, lines.filter((line) => line.part === part).slice(0, MOST_LINES)]));

function fromTitles(found) {
  const sorted = found.toSorted((a, b) => b.breaks - a.breaks || b.lines - a.lines);
  return sorted.flatMap((one) => {
    const isBack = one.kind === 'revert';
    const text = clean(`${isBack ? 'Taken back: ' : ''}${one.title.replace(/\s*\(#\d+\)$/, '')}`);
    const part = one.breaks || isBack ? 'changed' : one.kind === 'feat' ? 'new' : 'fixed';
    return text ? [{ part, text, phone: one.isOnPhones }] : [];
  });
}

function page(lines) {
  const shown = list(lines);
  const more = lines.length - Object.values(shown).flat().length;
  const parts = Object.entries(PARTS).filter(([part]) => shown[part].length);
  return [...parts.map(([part, name]) => `## ${name}\n\n${shown[part].map((line) => `- ${forGitHub(line.text)}`).join('\n')}`), ...(more ? [`And ${more} more.`] : [])].join('\n\n');
}

function phone(lines) {
  const shown = list(lines.filter((line) => line.phone));
  const parts = Object.entries(PARTS).filter(([part]) => shown[part].length);
  return parts.map(([part, name]) => `${name}\n\n${shown[part].map((line) => `- ${line.text.replaceAll('`', '')}`).join('\n')}`).join('\n\n');
}

export function write({ from, found }, since, tag) {
  const last = since.slice(1);
  const lines = fromTitles(found);
  const all = [
    `What's new since ${last}. Nobody has tried this one by hand, so it may break.`,
    page(lines) || (found.length ? '' : "There's nothing in it that you'd notice."),
    `[Everything since ${last}](https://github.com/dcramer/meh/compare/${from}...${tag})`,
  ]
    .filter(Boolean)
    .join('\n\n');
  return { page: `${all}\n`, phone: phone(lines) };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [since, tag, to] = process.argv.slice(2);
    const notes = write(commits(since), since, tag);
    writeFileSync(to, notes.page);
    const end = randomUUID();
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `phone<<${end}\n${notes.phone}\n${end}\n`);
  } catch (error) {
    console.log(`::warning::This nightly has no notes: ${error instanceof Error ? error.message.split('\n')[0] : error}`);
    process.exit(1);
  }
}
