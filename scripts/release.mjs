import { execFileSync } from 'node:child_process';
import { appendFileSync, openAsBlob, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { PARTS, read, sumsIn } from './verify/record.mjs';
import { isNewer } from './verify/release.mjs';

const { GITHUB_OUTPUT, GITHUB_STEP_SUMMARY, GITHUB_REPOSITORY, GH_TOKEN } = process.env;
const releases = 'repos/{owner}/{repo}/releases';
const run = (command, ...args) => execFileSync(command, args, { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }).trim();
const api = (...args) => JSON.parse(run('gh', 'api', ...args) || 'null');
const numbers = (version) => {
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version) || version.split('.').some((part) => Number(part) > 0xffffffff)) throw new Error('Use a version such as 0.5.0');
  return version.split('.').map(Number);
};

function check(commit, version, since) {
  const latest = api(`${releases}/latest`).tag_name;
  if (since && latest !== since) throw new Error(`The latest release changed from ${since} to ${latest}`);
  const previous = run('scripts/from-main.sh', latest);
  if (previous === commit || run('git', 'merge-base', previous, commit) !== previous) throw new Error(`There is no newer commit here. Choose a commit after ${latest}`);
  if (!isNewer(numbers(version), numbers(latest.slice(1)))) throw new Error(`Choose a version after ${latest}`);
  if (run('git', 'tag', '--list', `v${version}`)) throw new Error(`v${version} is taken`);
  return latest;
}

function drafts() {
  const all = api('--paginate', '--slurp', `${releases}?per_page=100`).flat();
  const waiting = all.filter((item) => item.draft && !item.prerelease);
  if (waiting.some((item) => item.assets.length)) throw new Error('A draft has files already. Publish it or delete it first');
  return waiting;
}

function look() {
  if (process.env.COMMIT && !/^[0-9a-f]{40}$/.test(process.env.COMMIT)) throw new Error('Use a full commit of main');
  const commit = run('scripts/from-main.sh', process.env.COMMIT || run('git', 'rev-parse', 'origin/main'));
  const version = process.env.VERSION || run('scripts/version.sh', '--name');
  const since = check(commit, version);
  if (!readFileSync('scripts/notice.txt', 'utf8').split('\n').includes('version latest')) throw new Error('scripts/notice.txt holds everybody at another version');
  drafts();
  appendFileSync(GITHUB_OUTPUT, `commit=${commit}\nversion=${version}\nsince=${since}\n`);
}

function draft(notes) {
  const { COMMIT, VERSION, SINCE } = process.env;
  check(COMMIT, VERSION, SINCE);
  for (const old of drafts()) api('--method', 'DELETE', `${releases}/${old.id}`);
  const made = api(releases, '-F', 'draft=true', '-f', `tag_name=v${VERSION}`, '-f', `target_commitish=${COMMIT}`, '-f', `name=meh ${VERSION}`, '-F', `body=@${notes}`);
  appendFileSync(GITHUB_OUTPUT, `id=${made.id}\n`);
}

async function ready(folder) {
  const [version, commit, id, since] = readFileSync(join(folder, 'build'), 'utf8').trim().split(/\s+/);
  if (!/^\d+$/.test(id) || !since) throw new Error('This run has no draft');
  const sums = sumsIn(folder);
  for (const part of Object.values(PARTS)) {
    const tried = read(`${folder}.verified`, part);
    if (tried.commit !== commit || tried.previous !== since.slice(1) || JSON.stringify(tried.sums) !== JSON.stringify(sums)) throw new Error('The files changed since verification');
  }
  const remaining = () => {
    check(commit, version, since);
    const item = api(`${releases}/${id}`);
    if (!item.draft || item.prerelease || item.tag_name !== `v${version}` || item.target_commitish !== commit) throw new Error('The original draft is gone or changed');
    const missing = new Set(Object.keys(sums));
    for (const { name, digest, state, id: asset } of item.assets) {
      if (state === 'starter' && missing.has(name)) {
        api('--method', 'DELETE', `${releases}/assets/${asset}`);
        continue;
      }
      if (!missing.delete(name) || digest !== `sha256:${sums[name]}`) throw new Error(`GitHub has a different ${name}`);
    }
    return { missing, url: item.html_url };
  };
  const upload = async (name) => {
    const body = await openAsBlob(join(folder, name));
    const response = await fetch(`https://uploads.github.com/repos/${GITHUB_REPOSITORY}/releases/${id}/assets?name=${encodeURIComponent(name)}`, {
      method: 'POST', headers: { Authorization: `Bearer ${GH_TOKEN}`, 'Content-Type': 'application/octet-stream' }, body,
    });
    if (!response.ok) throw new Error(`GitHub refused ${name} (${response.status})`);
  };
  const { missing } = remaining();
  for (const name of missing) if (name !== 'notice') await upload(name);
  const left = remaining().missing;
  if (left.size === 1 && left.has('notice')) await upload('notice');
  const result = remaining();
  if (result.missing.size) throw new Error('GitHub is missing files');
  appendFileSync(GITHUB_STEP_SUMMARY, `[Read and publish meh ${version}](${result.url})\n\nNot tried: installing and updating on Windows, and Linux on ARM.\n`);
}

const [step, path] = process.argv.slice(2);
await ({ look, draft, ready })[step](path);
