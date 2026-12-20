const NAME = { line: 20, letter: 8.1 };
const TEXT = { line: 17, letter: 6.7 };

export function linesOf(text, width, letter) {
  if (!text) return 0;
  const most = Math.max(1, Math.floor(width / letter));
  let [lines, used] = [1, 0];
  for (const word of text.split(" ")) {
    const next = used ? used + 1 + word.length : word.length;
    if (used && next > most) [lines, used] = [lines + 1, word.length];
    else used = next;
  }
  return lines;
}

export const heightOf = ({ name, text }, width) => linesOf(name, width, NAME.letter) * NAME.line + linesOf(text, width, TEXT.letter) * TEXT.line;

export const widthOf = (text) => text.length * TEXT.letter;
