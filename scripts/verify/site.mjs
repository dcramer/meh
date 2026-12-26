import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import timers from 'node:timers/promises';
import { BUILDS } from '../../web/site/src/download.js';
import { listedIn } from './record.mjs';

const SITE = 'https://meh.tools';
const PROGRAMS = { mac: 'dmg', windows: 'exe' };

const readsUntil = (signal) => {
  const get = async (path) => {
    const answer = await fetch(`${SITE}${path}`, { cache: 'no-store', signal });
    if (!answer.ok) throw new Error(`${path} answers ${answer.status}`);
    return answer;
  };
  const isThe = async (path, expected, what) => {
    const sum = createHash('sha256');
    for await (const part of (await get(path)).body) sum.update(part);
    if (!expected || sum.digest('hex') !== expected) throw new Error(`${path} isn't the ${what} that was verified`);
  };
  return { get, isThe };
};

export const notOffered = (names) => {
  const offered = Object.keys(BUILDS).map((build) => `meh-${build}.${PROGRAMS[build.split('-')[0]] ?? 'tar.gz'}`);
  return names.filter((name) => name.startsWith('meh-') && !offered.includes(name));
};

export async function site({ check, release: { version }, notice, sums, until }) {
  const signal = AbortSignal.timeout(Math.max(until * 1000 - Date.now(), 0));
  const { get, isThe } = readsUntil(signal);
  const files = new Map();
  await check(`meh.tools offers ${version}, as it was verified`, async () => {
    const offered = readFileSync(notice);
    if (createHash('sha256').update(offered).digest('hex') !== sums.notice) throw new Error("the folder's notice isn't the one that was verified");
    while (!offered.equals(await (await get('/releases/notice')).bytes())) await timers.setTimeout(15_000, undefined, { signal });
    await isThe('/install', sums.install, 'install command');
    await isThe(`/releases/${version}/release.txt`, sums['release.txt'], 'list of files');
    const list = await (await get(`/releases/${version}/release.txt`)).text();
    for (const [name, sum] of listedIn(list)) files.set(name, sum);
  });
  await check('Every file arrives from meh.tools as it was verified', async () => {
    if (!files.size) throw new Error("the list of files isn't the right one");
    await isThe(`/releases/${version}/release.txt.sig`, sums['release.txt.sig'], 'signature');
    await Promise.all([...files].map(([name, sum]) => isThe(`/releases/${version}/${name}`, sum, name)));
  });
  await check('Every app of the release has a download button', () => {
    if (!files.size) throw new Error("the list of files isn't the right one");
    const hidden = notOffered([...files.keys()]);
    if (hidden.length) throw new Error(`the site doesn't offer ${hidden.join(' and ')}. web/site/src/download.js lists what it does`);
  });
  await check('Every download button leads to its app', async () => {
    await Promise.all(Object.keys(BUILDS).map(async (build) => {
      const kind = PROGRAMS[build.split('-')[0]];
      if (kind) {
        return isThe(`/download/${build}`, files.get(`meh-${build}.${kind}`), 'app');
      }
      if (!files.has(`meh-${build}.tar.gz`)) throw new Error(`the site offers meh for ${build}, and this release has none`);
      const page = await get(`/download/${build}`);
      const says = (await page.text()).replace(/<[^>]*>/g, '');
      if (!page.url.startsWith(`${SITE}/docs/setup/`) || !says.includes(`${SITE}/install`)) throw new Error(`/download/${build} doesn't lead to the install command`);
    }));
  });
}
