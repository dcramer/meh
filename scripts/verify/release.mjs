export const MEHDS = ['mehd-linux-x64', 'mehd-linux-arm64', 'mehd-darwin-x64', 'mehd-darwin-arm64'];
export const APPS = ['meh-mac-arm64.dmg', 'meh-mac-x64.dmg', 'meh-windows-x64.exe', 'meh-linux-x64.tar.gz', 'meh-linux-arm64.tar.gz'];
export const OLDEST_MACOS = [14, 0];
export const OLDEST_GLIBC = [2, 35];
export const OLDEST_CXX = [3, 4, 30];

export const isNewer = (one, other) => {
  const at = one.findIndex((part, index) => part !== (other[index] ?? 0));
  return at >= 0 && one[at] > (other[at] ?? 0);
};
