import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const drawings = join(root, 'ios/Meh/Assets.xcassets/Icons');
const ours = readdirSync(drawings)
  .filter((set) => set.endsWith('.imageset'))
  .map((set) => set.slice(0, -'.imageset'.length));
for (const name of ours) {
  const svg = join(drawings, name + '.imageset', name + '.svg');
  if (!existsSync(svg)) throw new Error('Missing drawing at ' + svg);
}

function lucide() {
  const metadata = execFileSync('cargo', ['metadata', '--locked', '--format-version', '1'], {
    cwd: root,
    maxBuffer: 1 << 28,
  });
  const packs = JSON.parse(metadata).packages.filter((pkg) => pkg.name === 'gpui-kit-assets');
  if (packs.length !== 1) throw new Error('Expected one gpui-kit-assets in Cargo.lock');
  return join(dirname(packs[0].manifest_path), 'assets/icons');
}

const [platform, destination] = process.argv.slice(2);
if (!['ios', 'android', 'list'].includes(platform)) throw new Error('Expected ios, android or list');
const ios = platform === 'ios';
const output = join(destination ?? join(root, 'target'), ios ? 'Lucide.xcassets' : 'lucide');
const stamp = join(output, '.inputs');
const hash = createHash('sha256')
  .update(readFileSync(join(root, 'Cargo.lock')))
  .update(readFileSync(import.meta.filename))
  .update(JSON.stringify(ours))
  .digest('hex');
if (ios && existsSync(stamp) && readFileSync(stamp, 'utf8') === hash) process.exit(0);

const source = lucide();
const icons = readdirSync(source)
  .filter((file) => file.endsWith('.svg'))
  .map((file) => file.slice(0, -4))
  .filter((name) => !ours.includes(name));
if (!icons.includes('puzzle')) throw new Error('Missing Lucide fallback icon');
if (platform === 'list') {
  console.log([...icons, ...ours].join('\n'));
  process.exit(0);
}

const number = String.raw`[-+]?(?:\d*\.)?\d+`;
const arc = new RegExp(`([ ,]*${number}[ ,]*${number}[ ,]+${number}[ ,]+)([01])[ ,]*([01])[ ,]*(${number}[ ,]*${number})`, 'gy');

function separateArcFlags(svg) {
  return svg.replace(/([aA])([\d., +\-]+)/g, (_, command, args) => command + args.replace(arc, '$1$2 $3 $4'));
}

const info = { author: 'xcode', version: 1 };
const properties = { 'preserves-vector-representation': true, 'template-rendering-intent': 'template' };
rmSync(output, { recursive: true, force: true });
mkdirSync(output, { recursive: true });
for (const name of icons) {
  const filename = name + '.svg';
  const folder = ios ? join(output, name + '.imageset') : output;
  if (ios) {
    mkdirSync(folder);
    const images = [{ filename, idiom: 'universal' }];
    writeFileSync(join(folder, 'Contents.json'), JSON.stringify({ images, info, properties }));
  }
  const svg = readFileSync(join(source, filename), 'utf8');
  writeFileSync(join(folder, filename), separateArcFlags(svg).replaceAll('currentColor', '#000'));
}
if (ios) {
  writeFileSync(join(output, 'Contents.json'), JSON.stringify({ info }));
  writeFileSync(stamp, hash);
}
