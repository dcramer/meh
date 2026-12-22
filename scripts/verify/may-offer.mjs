import { readFileSync } from 'node:fs';
import { sumOf, whyNotToOffer } from './record.mjs';
import { notOffered } from './site.mjs';

const [report, version, notice, published, previous, step] = process.argv.slice(2);
const files = readFileSync(published, 'utf8').trim().split('\n').filter(Boolean).map((line) => line.split(' '));
const onGitHub = Object.fromEntries(files.map(([digest, name]) => [name, digest.replace(/^sha256:/, '')]));
const why = whyNotToOffer(report, { version, previous: previous || null, onGitHub, notice: sumOf(notice) });
if (step === 'offer') why.push(...notOffered(Object.keys(onGitHub)).map((name) => `the site has no button for ${name}. Put it back in web/site/src/download.js, and with it what vercel.json does for that link`));
if (why.length) {
  console.error(why.join('\n'));
  process.exit(1);
}
