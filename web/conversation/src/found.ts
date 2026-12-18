const LINES = "p, li, .details > button, h1, h2, h3, h4, h5, h6, td, th, pre, blockquote, .step-line, .file";

const lower = (words: string[]) => [...new Set(words.map((word) => word.toLowerCase()))].filter(Boolean);

export function lineWith(node: HTMLElement, words: string[]): HTMLElement {
  const wanted = lower(words);
  let best = { line: node, has: 0, length: Infinity };
  for (const line of node.querySelectorAll<HTMLElement>(LINES)) {
    const text = line.textContent.toLowerCase();
    const has = wanted.filter((word) => text.includes(word)).length;
    if (has > best.has || (has && has === best.has && text.length < best.length)) best = { line, has, length: text.length };
  }
  return best.line;
}

export function pointOut(line: HTMLElement | null, words: string[] = []) {
  const ranges: Range[] = [];
  const texts = line && document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
  while (texts?.nextNode()) {
    const text = texts.currentNode as Text;
    const said = text.data.toLowerCase();
    for (const word of said.length === text.length ? lower(words) : []) {
      for (let at = said.indexOf(word); at >= 0; at = said.indexOf(word, at + word.length)) {
        const range = document.createRange();
        range.setStart(text, at);
        range.setEnd(text, at + word.length);
        ranges.push(range);
      }
    }
  }
  if (ranges.length) CSS.highlights?.set("found", new Highlight(...ranges));
  else CSS.highlights?.delete("found");
}
