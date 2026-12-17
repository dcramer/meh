import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

const packagesIn = (lockfile) => {
  const { '': _itself, ...packages } = JSON.parse(readFileSync(lockfile, 'utf8')).packages;
  return packages;
};

function isInstalled(folder) {
  const record = join(folder, 'node_modules/.package-lock.json');
  if (!existsSync(record)) return false;
  const wanted = packagesIn(join(folder, 'package-lock.json'));
  const installed = packagesIn(record);
  const isSame = (name) => installed[name].version === wanted[name]?.version && installed[name].integrity === wanted[name]?.integrity;
  const canBeLeftOut = (name) => wanted[name].optional;
  return Object.keys(installed).every(isSame) && Object.keys(wanted).every((name) => name in installed || canBeLeftOut(name));
}

for (const folder of process.argv.slice(2)) {
  if (!isInstalled(folder)) console.log(folder);
}
