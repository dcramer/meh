import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const read = (file) => readFileSync(join(root, file), 'utf8');
const SITE = 'web/site/src/content/docs';
const files = execFileSync('git', ['ls-files', '*.md', '*.mdx'], { cwd: root, encoding: 'utf8' })
  .split('\n')
  .filter((file) => file && basename(file) !== 'CLAUDE.md' && existsSync(join(root, file)));

const PAGES = `${SITE}/docs/`;

test('agents hear of each file in docs, and of no other', () => {
  const listed = [...read('AGENTS.md').matchAll(/`(docs\/[\w-]+\.md)`/g)].map(([, file]) => file);
  assert.deepEqual([...new Set(listed)].sort(), files.filter((file) => file.startsWith('docs/')).sort());
});

const heading = (line) => line.replace(/^#+ /, '').toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').trim().replace(/\s/g, '-');
const headings = (file) => (read(file).replace(/```[\s\S]*?```/g, '').match(/^#+ .*$/gm) ?? []).map(heading);
const pageAt = (name) => [`${name}.mdx`, `${name}/index.mdx`].find((file) => existsSync(join(root, PAGES, file))) ?? `${name}.mdx`;
const onSite = (link) => link.replace(/^https:\/\/meh\.tools\/docs\/([\w/-]*)/, (_, name) => `/${PAGES}${pageAt(name.replace(/\/$/, '') || 'index')}`);

test('each link in a doc for agents leads somewhere', () => {
  const lost = files
    .filter((file) => !file.startsWith(SITE))
    .flatMap((file) =>
      [...read(file).matchAll(/\]\(([^)\s]+)\)/g)]
        .map(([, link]) => onSite(link))
        .filter((link) => !/^\w+:/.test(link))
        .filter((link) => {
          const [path, place] = link.split('#');
          const from = path.startsWith('/') ? root : resolve(root, dirname(file));
          const to = path ? relative(root, join(from, path)) : file;
          return !existsSync(join(root, to)) || (place && /\.mdx?$/.test(to) && !headings(to).includes(place));
        })
        .map((link) => `${file}: ${link}`),
    );
  assert.deepEqual(lost, []);
});

test('each source file a doc for agents names is there', () => {
  const all = execFileSync('git', ['ls-files'], { cwd: root, encoding: 'utf8' }).split('\n').filter((file) => existsSync(join(root, file)));
  const gone = files
    .filter((file) => !file.startsWith(SITE))
    .flatMap((file) =>
      [...read(file).matchAll(/`([\w.-]+(?:\/[\w.-]+)+\.(?:rs|swift|ts|mjs|sh|yml|md|txt))`/g)]
        .filter(([, path]) => !all.some((one) => `/${one}`.endsWith(`/${path}`)))
        .map(([, path]) => `${file}: ${path}`),
    );
  assert.deepEqual(gone, [], 'Say where it is now, or take the sentence out');
});
