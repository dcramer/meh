const MAX_BUFFER = 16 * 1024;
const MAX_SUMMARY = 240;
const FALLBACK_CHARS = 120;

const HEADING = /^ {0,3}\*\*([^*\r\n]+)\*\*[ \t]*$/;
const SENTENCE = /[.?!]["'”’)]?(?=\s)|[。！？]["'”’）」』]?/;

function latestHeading(text) {
  let heading = null;
  let fence = null;
  const lines = text.split('\n');
  for (let i = 0; i < lines.length - 1; i++) {
    const line = lines[i].replace(/\r$/, '');
    const trimmed = line.trimStart();
    if (fence) {
      if (trimmed.startsWith(fence) && trimmed.slice(fence.length).trim() === '') fence = null;
      continue;
    }
    const opened = /^(```+|~~~+)/.exec(trimmed)?.[1];
    if (opened && !(opened[0] === '`' && trimmed.slice(opened.length).includes('`'))) {
      fence = opened;
      continue;
    }
    const match = HEADING.exec(line);
    if (match) heading = match[1].trim();
  }
  return heading;
}

function clean(text) {
  const collapsed = text
    .replace(/\[([^\n\]]+)\]\([^\n)]+\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\*\*([^*\s][^*]*?[^*\s]|[^*\s])\*\*/g, '$1')
    .replace(/^#+\s+/, '')
    .replace(/^[-*]\s+/, '')
    .replace(/\s+/g, ' ')
    .trim();
  if (!collapsed) return null;
  if (collapsed.length <= MAX_SUMMARY) return collapsed;
  let cut = MAX_SUMMARY - 1;
  const space = collapsed.lastIndexOf(' ', cut);
  if (space > cut / 2) cut = space;
  return `${collapsed.slice(0, cut).trimEnd()}…`;
}

export class ThoughtLine {
  #buffer = '';
  #firstSentence = null;
  #emitted = null;

  clear() {
    this.#buffer = '';
    this.#firstSentence = null;
    this.#emitted = null;
  }

  push(chunk) {
    if (!chunk) return null;
    this.#buffer += chunk;
    if (this.#firstSentence === null) {
      const plain = this.#buffer.replace(/\r/g, '');
      const match = SENTENCE.exec(plain);
      if (match) this.#firstSentence = clean(plain.slice(0, match.index + match[0].length));
      else if (plain.includes('\n\n')) this.#firstSentence = clean(plain.split('\n\n')[0]);
    }
    if (this.#buffer.length > MAX_BUFFER * 2) {
      const cut = this.#buffer.indexOf('\n', this.#buffer.length - MAX_BUFFER);
      this.#buffer = cut >= 0 ? this.#buffer.slice(cut + 1) : this.#buffer.slice(-MAX_BUFFER);
    }
    const heading = latestHeading(this.#buffer);
    let summary = heading ? clean(heading) : this.#firstSentence;
    if (!summary) {
      const candidate = clean(this.#buffer);
      if (candidate && candidate.length >= FALLBACK_CHARS) summary = candidate;
    }
    if (summary && summary !== this.#emitted) {
      this.#emitted = summary;
      return summary;
    }
    return null;
  }
}
