const NO_SITE_ENDS_IN = /\.(?:js|jsx|mjs|cjs|ts|tsx|mts|json|jsonl|yaml|yml|toml|lock|html|htm|css|scss|xml|svg|png|jpg|jpeg|gif|pdf|txt|csv|sql|cpp|hpp|go|rb|kt|swift|php|vue|svelte|proto|ini|cfg|conf|log|mdx|ipynb|bat|exe)$/;
const FILES_AND_SITES_END_IN = /\.(?:md|rs|sh|py|pl|cc|so|ml|tf|ps|java|zip|mov)$/;
const HOSTS_CODE = /^(?:github\.com|gist\.github\.com|raw\.githubusercontent\.com|gitlab\.com|bitbucket\.org|codeberg\.org)$/;

const bare = (host: string) => host.replace(/^www\./, "");

export function disguised(label: string, url: string): string | null {
  const shown = /^\s*(?:https?:\/\/)?((?:[a-z0-9-]+\.)+[a-z]{2,})(?=[/:?#\s]|$)/i.exec(label)?.[1]?.toLowerCase();
  const { hostname, pathname } = new URL(url);
  if (!shown || !hostname || bare(shown) === bare(hostname) || NO_SITE_ENDS_IN.test(shown)) return null;
  const isThatFile = FILES_AND_SITES_END_IN.test(shown) && HOSTS_CODE.test(hostname) && pathname.toLowerCase().endsWith(`/${shown}`);
  return isThatFile ? null : hostname;
}
