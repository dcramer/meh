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
  const wanted = lower(words);
  if (line && wanted.length) {
    const nodes: { node: Text; start: number; end: number }[] = [];
    let whole = "";
    const texts = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const node = texts.currentNode as Text;
      const start = whole.length;
      whole += node.data;
      nodes.push({ node, start, end: whole.length });
    }
    const said = whole.toLowerCase();
    if (said.length === whole.length) {
      const locate = (offset: number, isEnd: boolean): [Text, number] | null => {
        for (const item of nodes) {
          if (isEnd ? offset <= item.end : offset < item.end) return [item.node, offset - item.start];
        }
        return null;
      };
      for (const word of wanted) {
        for (let at = said.indexOf(word); at >= 0; at = said.indexOf(word, at + word.length)) {
          const from = locate(at, false);
          const to = locate(at + word.length, true);
          if (from && to) {
            const range = document.createRange();
            range.setStart(from[0], from[1]);
            range.setEnd(to[0], to[1]);
            ranges.push(range);
          }
        }
      }
    }
  }
  if (ranges.length) CSS.highlights?.set("found", new Highlight(...ranges));
  else CSS.highlights?.delete("found");
}
