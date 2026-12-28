const MAX_BUFFER = 16 * 1024;
const MAX_SUMMARY = 360;
const FALLBACK_CHARS = 80;

const HEADING = /^ {0,3}\*\*([^*\r\n]+)\*\*[ \t]*$/;
const ABBR = /(?:^|[^\p{L}\p{N}])(?:e\.g|i\.e|vs|cf)$/iu;

function latestSection(text) {
  let heading = null;
  let body = [];
  let fence = null;
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  for (const line of lines) {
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
    const inner = match?.[1].trim();
    if (inner) {
      heading = inner;
      body = [];
      continue;
    }
    body.push(line);
  }
  return { heading, body: body.join('\n') };
}

function stripLinks(input) {
  let out = '';
  let rest = input;
  while (rest.length) {
    const start = rest.indexOf('[');
    if (start < 0) {
      out += rest;
      break;
    }
    out += rest.slice(0, start);
    const after = rest.slice(start + 1);
    const mid = after.indexOf('](');
    if (mid < 0) {
      out += '[';
      rest = after;
      continue;
    }
    const label = after.slice(0, mid);
    const urlPart = after.slice(mid + 2);
    const end = urlPart.indexOf(')');
    if (end < 0 || label.includes('\n') || urlPart.slice(0, end).includes('\n')) {
      out += '[';
      rest = after;
      continue;
    }
    out += label;
    rest = urlPart.slice(end + 1);
  }
  return out;
}

function stripEmphasis(input) {
  let out = '';
  let rest = input;
  while (rest.length) {
    if (rest.startsWith('`')) {
      const after = rest.slice(1);
      const end = after.indexOf('`');
      if (end >= 0) {
        out += after.slice(0, end);
        rest = after.slice(end + 1);
        continue;
      }
      out += '`';
      rest = after;
      continue;
    }
    if (rest.startsWith('**')) {
      const after = rest.slice(2);
      const canOpen = after.length > 0 && !/^\s/.test(after);
      const end = canOpen ? after.indexOf('**') : -1;
      if (end > 0) {
        const inner = after.slice(0, end);
        if (!/\s$/.test(inner) && !inner.includes('`')) {
          out += inner;
          rest = after.slice(end + 2);
          continue;
        }
      }
      out += '**';
      rest = after;
      continue;
    }
    const cp = rest.codePointAt(0);
    const ch = String.fromCodePoint(cp);
    out += ch;
    rest = rest.slice(ch.length);
  }
  return out;
}

function stripLeadingMarkers(line) {
  let out = line;
  const hashMatch = /^(#+) /.exec(out);
  if (hashMatch) out = out.slice(hashMatch[0].length).trimStart();
  if (out.startsWith('- ') || out.startsWith('* ')) out = out.slice(2).trimStart();
  return out;
}

function plainText(text) {
  return stripLinks(text)
    .split('\n')
    .map((line) => stripEmphasis(stripLeadingMarkers(line.trim())))
    .join(' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function cutPrefix(chars, limit) {
  const slice = chars.slice(0, limit).join('');
  let cut = slice.length;
  const space = slice.lastIndexOf(' ');
  if (space > cut / 2) cut = space;
  const prefix = slice.slice(0, cut).trimEnd();
  return prefix ? `${prefix}…` : null;
}

function truncate(text, limit) {
  if (!text) return null;
  const chars = [...text];
  if (chars.length <= limit) return text;
  return cutPrefix(chars, limit - 1);
}

function fallbackPrefix(text) {
  const chars = [...text];
  if (chars.length < FALLBACK_CHARS) return null;
  return cutPrefix(chars, FALLBACK_CHARS - 1);
}

function isAbbreviation(before) {
  if (ABBR.test(before)) return true;
  const trimmed = before.trimStart();
  return trimmed.length > 0 && /^\d+$/.test(trimmed);
}

function sentenceEnds(text) {
  const ends = [];
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if ('。！？'.includes(ch)) {
      let end = i + 1;
      while (end < text.length && '"\'”’)」』'.includes(text[end])) end++;
      ends.push(end);
      i = end - 1;
      continue;
    }
    if ('.?!'.includes(ch)) {
      if (ch === '.' && isAbbreviation(text.slice(0, i))) continue;
      let end = i + 1;
      while (end < text.length && '"\'”’)'.includes(text[end])) end++;
      const atEnd = end === text.length;
      const beforeSpace = !atEnd && /\s/.test(text[end]);
      if (beforeSpace || (atEnd && (ch !== '.' || text.slice(0, i).includes(' ')))) {
        ends.push(end);
      }
      i = end - 1;
    }
  }
  return ends;
}

function completeSentences(text) {
  const ends = sentenceEnds(text);
  if (!ends.length) return null;
  let chosen = ends[0];
  for (const end of ends) {
    if ([...text.slice(0, end)].length <= MAX_SUMMARY) chosen = end;
    else break;
  }
  return truncate(text.slice(0, chosen).trim(), MAX_SUMMARY);
}

function extractParagraphSummary(body, hasHeading, allowFallback) {
  const paragraphs = [];
  let current = [];
  for (const line of body.split('\n')) {
    if (!line.trim()) {
      if (current.length) {
        paragraphs.push({ text: current.join('\n'), closed: true });
        current = [];
      }
    } else {
      current.push(line);
    }
  }
  if (current.length) paragraphs.push({ text: current.join('\n'), closed: false });

  for (let i = paragraphs.length - 1; i >= 0; i--) {
    const { text, closed } = paragraphs[i];
    const plain = plainText(text);
    if (!plain) continue;
    const sentences = completeSentences(plain);
    if (sentences) return sentences;
    if (closed) return truncate(plain, MAX_SUMMARY);
    if (i === 0 && !hasHeading && allowFallback && [...plain].length >= FALLBACK_CHARS) {
      return fallbackPrefix(plain);
    }
  }
  return null;
}

export class ThoughtLine {
  #buffer = '';
  #emitted = null;

  clear() {
    this.#buffer = '';
    this.#emitted = null;
  }

  push(chunk) {
    if (!chunk) return null;
    this.#buffer += chunk;
    if (this.#buffer.length > MAX_BUFFER * 2) {
      const cut = this.#buffer.indexOf('\n', this.#buffer.length - MAX_BUFFER);
      this.#buffer = cut >= 0 ? this.#buffer.slice(cut + 1) : this.#buffer.slice(-MAX_BUFFER);
    }
    const { heading, body } = latestSection(this.#buffer);
    const summary =
      extractParagraphSummary(body, Boolean(heading), this.#emitted === null) ??
      (heading ? truncate(plainText(heading), MAX_SUMMARY) : null);
    if (summary && summary !== this.#emitted) {
      this.#emitted = summary;
      return summary;
    }
    return null;
  }
}
