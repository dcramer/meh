import { randomUUID } from 'node:crypto';
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { commits } from './nightly-notes/commits.mjs';
import { contributors, identities } from './nightly-notes/contributors.mjs';

const PARTS = { new: 'New', changed: 'Changed for you', fixed: 'Fixed' };
const MOST_LINES = 12;
const LONGEST_LINE = 300;
const LONGEST_LEAD = 90;
const IPHONE_BETA = 'For iPhone and iPad, [join the TestFlight beta](https://meh.tools/iphone).';
const LONGEST_ANSWER = 64 * 1024;
const NAMES_A_COMMIT = /^[0-9a-f]{12,40}$/;
const HAS_A_LINK = /:\/\/|\bwww\.|\S@\S+\.\S/i;
const HAS_A_COMMIT = /\b(?!ed25519\b)(?=[a-f]*\d)(?=\d*[a-f])[0-9a-f]{7,40}\b/i;

function clean(text) {
  if (typeof text !== 'string') return null;
  const line = text.replace(/[\p{C}\p{Z}\s]+/gu, ' ').trim();
  const shown = line.replaceAll('`', '');
  return !shown || line.length > LONGEST_LINE || HAS_A_LINK.test(shown) || HAS_A_COMMIT.test(shown) ? null : line;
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

export function fromAnswer(answer, found) {
  if (!answer || answer.length > LONGEST_ANSWER) return null;
  let said;
  try {
    said = JSON.parse(answer);
  } catch {
    return null;
  }
  const all = Object.keys(PARTS).flatMap((part) => (Array.isArray(said?.[part]) ? said[part].map((line) => ({ part, line })) : []));
  const good = all.flatMap(({ part, line }) => {
    const [lead, rest] = [clean(line?.lead), typeof line?.rest === 'string' && !line.rest.trim() ? '' : clean(line?.rest)];
    if (!lead || lead.length > LONGEST_LEAD || rest === null) return [];
    const named = Array.isArray(line.commits) ? line.commits : [];
    const from = named.map((name) => typeof name === 'string' && NAMES_A_COMMIT.test(name) && found.find((one) => one.hash.startsWith(name)));
    if (!from.length || !from.every(Boolean)) return [];
    return [{ part, lead, text: rest, phone: line.phone === true && from.some((one) => one.isOnPhones) }];
  });
  return good.length && good.length * 2 >= all.length ? good : null;
}

function page(lines) {
  const shown = list(lines);
  const more = lines.length - Object.values(shown).flat().length;
  const parts = Object.entries(PARTS).filter(([part]) => shown[part].length);
  return [...parts.map(([part, name]) => `## ${name}\n\n${shown[part].map((line) => `- ${[line.lead && `**${forGitHub(line.lead)}**`, forGitHub(line.text)].filter(Boolean).join(' ')}`).join('\n')}`), ...(more ? [`And ${more} more.`] : [])].join('\n\n');
}

function phone(lines) {
  const shown = list(lines.filter((line) => line.phone));
  const parts = Object.entries(PARTS).filter(([part]) => shown[part].length);
  return parts.map(([part, name]) => `${name}\n\n${shown[part].map((line) => `- ${[line.lead, line.text].filter(Boolean).join(' ').replaceAll('`', '')}`).join('\n')}`).join('\n\n');
}

const isNightly = (tag) => tag.includes('-dev.');
const inWords = new Intl.ListFormat('en-GB');

function thanks(people) {
  const names = people.map(({ login, name }) => (login ? `@${login}` : forGitHub(name)));
  return names.length ? `**Thank you** to ${inWords.format(names)} for helping to make this release.` : '';
}

function whoHelped(from) {
  try {
    return contributors(identities(from));
  } catch (error) {
    console.log(`::warning::The notes thank nobody, since GitHub didn't say who helped${error.status ? ` (gh ended with ${error.status})` : ''}`);
    return [];
  }
}

export function write({ from, found }, since, tag, answer, people = []) {
  const last = since.slice(1);
  const written = fromAnswer(answer, found);
  const lines = written ?? fromTitles(found);
  const all = [
    isNightly(tag) ? `What's new since ${last}. Nobody has tried this one by hand, so it may break.` : `What's new since ${last}. meh is still in beta. ${IPHONE_BETA}`,
    page(lines) || (found.length ? '' : "There's nothing in it that you'd notice."),
    isNightly(tag) ? '' : thanks(people),
    `[Everything since ${last}](https://github.com/dcramer/meh/compare/${from}...${tag})`,
  ]
    .filter(Boolean)
    .join('\n\n');
  return { page: `${all}\n`, phone: phone(lines), isDropped: Boolean(answer) && !written };
}

if (process.argv[1] === import.meta.filename) {
  try {
    const [since, tag, to, from] = process.argv.slice(2);
    const all = commits(since);
    const answer = from && existsSync(from) && readFileSync(from, 'utf8');
    const notes = write(all, since, tag, answer, isNightly(tag) ? [] : whoHelped(all.from));
    if (notes.isDropped) console.log("::warning::The notes are only a list of titles: too little of the model's answer can be used");
    writeFileSync(to, notes.page);
    const end = randomUUID();
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `phone<<${end}\n${notes.phone}\n${end}\n`);
  } catch (error) {
    console.log(`::warning::This build has no notes: ${error instanceof Error ? error.message.split('\n')[0] : error}`);
    process.exit(1);
  }
}
