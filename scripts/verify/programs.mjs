import { isNewer } from './release.mjs';

const CHIPS = { 0x01000007: 'x64', 0x0100000c: 'arm64' };
const [BUILD_VERSION, VERSION_MIN_MACOS] = [0x32, 0x24];
const LOADS = [0x0c, 0x80000018, 0x8000001f, 0x80000023];
const RUN_PATH = 0x8000001c;

export const machO = (bytes) => {
  if (bytes.length < 32) return undefined;
  if ([0xcafebabe, 0xcafebabf].includes(bytes.readUInt32BE(0))) return { chip: 'several' };
  if (bytes.readUInt32LE(0) !== 0xfeedfacf) return undefined;
  const chip = CHIPS[bytes.readUInt32LE(4)];
  const [loads, runPaths] = [[], []];
  let [at, oldest] = [32, undefined];
  const named = () => {
    const start = at + bytes.readUInt32LE(at + 8);
    return bytes.toString('utf8', start, bytes.indexOf(0, start));
  };
  for (let left = bytes.readUInt32LE(16); left > 0; left -= 1) {
    const command = bytes.readUInt32LE(at);
    if (command === BUILD_VERSION || command === VERSION_MIN_MACOS) {
      const its = bytes.readUInt32LE(at + (command === BUILD_VERSION ? 12 : 8));
      oldest = [its >>> 16, (its >>> 8) & 0xff];
    }
    if (LOADS.includes(command)) loads.push(named());
    if (command === RUN_PATH) runPaths.push(named());
    at += bytes.readUInt32LE(at + 4);
  }
  return { chip, oldest, loads, runPaths };
};

const newestOf = (text, wanted) => {
  const found = [...text.matchAll(wanted)].map(([, version]) => version.split('.').filter(Boolean).map(Number));
  return found.reduce((newest, one) => (!newest || isNewer(one, newest) ? one : newest), undefined);
};

export const elf = (bytes) => {
  if (bytes.length < 64 || bytes.readUInt32BE(0) !== 0x7f454c46) return undefined;
  const chip = { 62: 'x64', 183: 'arm64' }[bytes.readUInt16LE(18)];
  const [start, size, count] = [Number(bytes.readBigUInt64LE(32)), bytes.readUInt16LE(54), bytes.readUInt16LE(56)];
  const INTERPRETER = 3;
  const isStatic = !Array.from({ length: count }, (_, index) => bytes.readUInt32LE(start + index * size)).includes(INTERPRETER);
  const text = bytes.toString('latin1');
  return { chip, isStatic, glibc: newestOf(text, /GLIBC_([\d.]+)/g), cxx: newestOf(text, /GLIBCXX_([\d.]+)/g) };
};

export const windows = (bytes) => {
  if (bytes.length < 64 || bytes.toString('latin1', 0, 2) !== 'MZ') return undefined;
  return { chip: { 0x8664: 'x64', 0xaa64: 'arm64' }[bytes.readUInt16LE(bytes.readUInt32LE(60) + 4)] };
};
