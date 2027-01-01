import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const drawings = join(root, 'ios/Meh/Assets.xcassets/Icons');
const engraved = join(root, 'brand/icons/engraved');
const ours = readdirSync(drawings)
  .filter((set) => set.endsWith('.imageset'))
  .map((set) => set.slice(0, -'.imageset'.length));
for (const name of ours) {
  const svg = join(drawings, name + '.imageset', name + '.svg');
  if (!existsSync(svg)) throw new Error('Missing drawing at ' + svg);
}

function lucide() {
  const host = execFileSync('rustc', ['--print', 'host-tuple'], { cwd: root, encoding: 'utf8' }).trim();
  const metadata = execFileSync('cargo', ['metadata', '--locked', '--format-version', '1', '--filter-platform', host], {
    cwd: root,
    maxBuffer: 1 << 28,
  });
  const packs = JSON.parse(metadata).packages.filter((pkg) => pkg.name === 'gpui-kit-assets');
  if (packs.length !== 1) throw new Error('Expected one gpui-kit-assets in Cargo.lock');
  return join(dirname(packs[0].manifest_path), 'assets/icons');
}

const number = String.raw`[-+]?(?:\d*\.)?\d+`;
const pair = `${number}[ ,]*${number}`;
const arc = new RegExp(`([ ,]*${pair}(?:[ ,]+|(?=[+-]))${number}[ ,]+)([01])[ ,]*([01])[ ,]*(${pair})`, 'gy');

function separateArcFlags(svg) {
  return svg.replace(/([aA])([\d., +\-]+)/g, (_, command, args) => command + args.replace(arc, '$1$2 $3 $4'));
}

const [platform, destination] = process.argv.slice(2);
if (!['ios', 'android', 'list'].includes(platform)) throw new Error('Expected ios, android or list');
const ios = platform === 'ios';
const output = join(destination ?? join(root, 'target'), ios ? 'Lucide.xcassets' : 'lucide');
const stamp = join(output, '.inputs');
const lock = readFileSync(join(root, 'Cargo.lock'), 'utf8');
const pack = lock.split('[[package]]').filter((pkg) => /^name = "gpui-kit-assets"$/m.test(pkg));
const engravings = new Map(readdirSync(engraved).map((file) => [file.slice(0, -4), readFileSync(join(engraved, file), 'utf8')]));
const hash = createHash('sha256')
  .update(pack.length === 1 ? pack[0] : lock)
  .update(readFileSync(import.meta.filename))
  .update(JSON.stringify([ours, ...engravings]))
  .digest('hex');
if (ios && existsSync(stamp) && readFileSync(stamp, 'utf8') === hash) process.exit(0);
const list = join(root, 'target/phone-icons', hash);
if (platform === 'list' && existsSync(list)) {
  process.stdout.write(readFileSync(list));
} else {
  generate();
}

function generate() {
  const source = lucide();
  const pack = readdirSync(source)
    .filter((file) => file.endsWith('.svg'))
    .map((file) => file.slice(0, -4));
  const icons = [...new Set([...engravings.keys(), ...pack])].filter((name) => !ours.includes(name));
  if (!icons.includes('puzzle')) throw new Error('Missing Lucide fallback icon');
  const names = [...icons, ...ours].join('\n') + '\n';
  mkdirSync(dirname(list), { recursive: true });
  const temporary = list + '.' + process.pid;
  writeFileSync(temporary, names);
  renameSync(temporary, list);
  if (platform === 'list') return process.stdout.write(names);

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
    const svg = engravings.get(name) ?? separateArcFlags(readFileSync(join(source, filename), 'utf8'));
    writeFileSync(join(folder, filename), svg.replaceAll('currentColor', '#000'));
  }
  if (ios) {
    writeFileSync(join(output, 'Contents.json'), JSON.stringify({ info }));
    writeFileSync(stamp, hash);
  }
}
