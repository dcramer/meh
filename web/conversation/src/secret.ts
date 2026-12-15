// A guess, for a warning someone can dismiss (NY2). Missing one costs more than an
// extra warning, but a warning on every file name would teach people to ignore it.

const KNOWN = [
  /\b(?:sk|pk|rk)[-_](?:live|test|ant|proj|or)?[-_]?[A-Za-z0-9_-]{16,}/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}/,
  /\bgithub_pat_[A-Za-z0-9_]{20,}/,
  /\bglpat-[A-Za-z0-9_-]{16,}/,
  /\bxox[abeoprs]-[A-Za-z0-9-]{10,}/,
  /\bnpm_[A-Za-z0-9]{20,}/,
  /\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/,
  /\bAIza[A-Za-z0-9_-]{30,}/,
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/,
  /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
  /\b[a-z][a-z0-9+.-]*:\/\/[^\s/:@]+:[^\s/@]+@/i,
  /\b(?:password|passwd|passphrase|pwd|secret|token|api[ _-]?key)\b["']?\s*(?:is|=|:)\s*["']?[^\s"']{6,}/i,
];

export function looksSecret(text: string): boolean {
  return KNOWN.some((known) => known.test(text)) || text.split(/\s+/).some(looksRandom);
}

function looksRandom(word: string): boolean {
  word = word.replace(/^["'`(]+|["'`),.;:]+$/g, "");
  if (word.length < 8 || word.length > 512) return false;
  if (/^[a-z]+:\/\//i.test(word) || /^[0-9a-f]{8}-[0-9a-f-]{27}$/i.test(word)) return false;
  // 40 is a git commit, and shorter is usually one too.
  if (/^[0-9a-f]+$/i.test(word)) return word.length === 32 || word.length > 40;

  const kinds = [/[a-z]/, /[A-Z]/, /[0-9]/].filter((kind) => kind.test(word)).length;
  if (kinds < 3) return false;
  // "Tr0ub4dor&3": every kind of character in one word, and nothing a path needs.
  if (/[!#$%^&*?~+=]/.test(word) && !/[/\\(){}[\]<>]/.test(word)) return true;
  return word.length >= 20 && /^[A-Za-z0-9_+/=-]+$/.test(word) && entropy(word) > 3.7;
}

function entropy(word: string): number {
  const counts = new Map<string, number>();
  for (const char of word) counts.set(char, (counts.get(char) ?? 0) + 1);
  let bits = 0;
  for (const count of counts.values()) bits -= (count / word.length) * Math.log2(count / word.length);
  return bits;
}
