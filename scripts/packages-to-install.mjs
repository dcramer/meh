import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const packagesIn = (lockfile) => {
  const { '': _itself, ...packages } = JSON.parse(readFileSync(lockfile, 'utf8')).packages;
  return packages;
};

const libc = () => (process.report.getReport().header.glibcVersionRuntime ? 'glibc' : 'musl');
const allows = (list, own) => !list.includes(`!${own}`) && (list.includes(own) || list.every((name) => name.startsWith('!')));

function isForThisComputer({ os, cpu, libc: libraries }) {
  if (!os && !cpu) return false;
  if (os && !allows(os, process.platform)) return false;
  if (cpu && !allows(cpu, process.arch)) return false;
  return !libraries || (process.platform === 'linux' && allows(libraries, libc()));
}

function versionIn(folder) {
  const about = join(folder, 'package.json');
  return existsSync(about) ? JSON.parse(readFileSync(about, 'utf8')).version : undefined;
}

function isInstalled(folder) {
  const record = join(folder, 'node_modules/.package-lock.json');
  if (!existsSync(record) || !existsSync(join(folder, 'package-lock.json'))) return false;
  const wanted = packagesIn(join(folder, 'package-lock.json'));
  const installed = packagesIn(record);
  const isSame = (name) => installed[name].version === wanted[name]?.version && installed[name].integrity === wanted[name]?.integrity;
  const isThere = (name) => versionIn(join(folder, name)) === installed[name].version;
  const canBeLeftOut = (name) => wanted[name].optional && !isForThisComputer(wanted[name]);
  return Object.keys(installed).every((name) => isSame(name) && isThere(name)) && Object.keys(wanted).every((name) => name in installed || canBeLeftOut(name));
}

for (const folder of process.argv.slice(2)) {
  if (!isInstalled(folder)) console.log(folder);
}
