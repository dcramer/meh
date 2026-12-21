import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { BUILDS } from '../../web/site/src/download.js';

const SITE = 'https://meh.tools';
const PROGRAMS = { mac: 'dmg', windows: 'exe' };

const get = async (path) => {
  const answer = await fetch(`${SITE}${path}`, { cache: 'no-store' });
  if (!answer.ok) throw new Error(`${path} answers ${answer.status}`);
  return answer;
};
const served = async (path) => {
  const sum = createHash('sha256');
  for await (const part of (await get(path)).body) sum.update(part);
  return sum.digest('hex');
};
const isThe = async (path, expected, what) => {
  if (!expected || (await served(path)) !== expected) throw new Error(`${path} isn't the ${what} that was verified`);
};

export async function site({ check, release: { version }, notice, sums }) {
  const files = new Map();
  await check(`meh.tools offers ${version}, as it was verified`, async () => {
    const offered = createHash('sha256').update(readFileSync(notice)).digest('hex');
    if (offered !== sums.notice) throw new Error("the folder's notice isn't the one that was verified");
    await isThe('/releases/notice', sums.notice, 'notice');
    await isThe('/install', sums.install, 'install command');
    await isThe(`/releases/${version}/release.txt`, sums['release.txt'], 'list of files');
    const list = await (await get(`/releases/${version}/release.txt`)).text();
    for (const line of list.trim().split('\n').slice(1)) {
      const [sum, name] = line.split(/\s+/);
      files.set(name, sum);
    }
  });
  await check('Every file arrives from meh.tools as it was verified', async () => {
    if (!files.size) throw new Error("the list of files isn't the right one");
    await isThe(`/releases/${version}/release.txt.sig`, sums['release.txt.sig'], 'signature');
    for (const [name, sum] of files) await isThe(`/releases/${version}/${name}`, sum, name);
  });
  await check('Every download button leads to its app', async () => {
    for (const build of Object.keys(BUILDS)) {
      const kind = PROGRAMS[build.split('-')[0]];
      if (kind) {
        await isThe(`/download/${build}`, files.get(`meh-${build}.${kind}`), 'app');
        continue;
      }
      if (!files.has(`meh-${build}.tar.gz`)) throw new Error(`the site offers meh for ${build}, and this release has none`);
      const page = await get(`/download/${build}`);
      const says = (await page.text()).replace(/<[^>]*>/g, '');
      if (!page.url.startsWith(`${SITE}/docs/setup/`) || !says.includes(`${SITE}/install`)) throw new Error(`/download/${build} doesn't lead to the install command`);
    }
  });
}
