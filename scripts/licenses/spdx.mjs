export function parseExpression(text) {
  const words = text.replaceAll('/', ' OR ').match(/[()]|[^\s()]+/g) ?? [];
  const wrong = () => new Error(`"${text}" isn't a license expression`);
  const some = (joiner, kind, part) => {
    const parts = [part()];
    while (words[0] === joiner) {
      words.shift();
      parts.push(part());
    }
    return parts.length > 1 ? { [kind]: parts } : parts[0];
  };
  const any = () => some('OR', 'any', () => some('AND', 'all', one));
  const one = () => {
    const word = words.shift();
    if (word === '(') {
      const inside = any();
      if (words.shift() !== ')') throw wrong();
      return inside;
    }
    if (!word || !/^[A-Za-z0-9][\w.+-]*$/.test(word) || ['OR', 'AND', 'WITH'].includes(word)) throw wrong();
    return words[0] === 'WITH' ? `${word} ${words.shift()} ${words.shift() ?? ''}` : word;
  };
  const all = any();
  if (words.length) throw wrong();
  return all;
}

export function licensesToFollow(tree, allowed) {
  if (typeof tree === 'string') return allowed.includes(tree) ? [tree] : null;
  const parts = (tree.any ?? tree.all).map((part) => licensesToFollow(part, allowed));
  if (tree.any) {
    const possible = parts.filter(Boolean);
    return possible.length ? unique(possible.flat()) : null;
  }
  return parts.every(Boolean) ? unique(parts.flat()) : null;
}

const unique = (all) => [...new Set(all)];

const IN_WORDS = { blessing: 'Public domain' };

export function inWords(tree, inside = false) {
  if (typeof tree === 'string') return IN_WORDS[tree] ?? tree.replace(' WITH ', ' with ');
  const words = (tree.any ?? tree.all).map((part) => inWords(part, true)).join(tree.any ? ' or ' : ' and ');
  return inside ? `(${words})` : words;
}
