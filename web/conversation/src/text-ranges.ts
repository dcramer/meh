const INLINE = new Set(["A", "ABBR", "B", "BUTTON", "CODE", "DEL", "EM", "I", "INS", "KBD", "MARK", "S", "SPAN", "STRONG", "SUB", "SUP", "U"]);
const NOT_SAID = ".took, .mark, .code-head, .card-head, .card-fold, .stamp, .from, .reply-quote, .sets-goal, svg, button:not(.step-line, .words button, .md button)";

type Unit = { node: Text | HTMLBRElement; start: number; end: number };

const isSpace = (letter: string) => /\s/.test(letter);

export const folded = (words: string) => words.trim().toLowerCase().replace(/\s+/g, (space) => (space.split("\n").length > 2 ? "\n" : " "));

const blockOf = (node: Node) => {
  let at = node.parentElement;
  while (at && INLINE.has(at.tagName)) at = at.parentElement;
  return at;
};

export function rangesOf(root: Element, words: string, skips = ""): Range[] {
  const needle = folded(words);
  if (!needle) return [];
  const without = skips ? `${NOT_SAID}, ${skips}` : NOT_SAID;
  const found: Range[] = [];
  const texts = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, (node) =>
    node instanceof Element && node.matches(without) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
  );
  let block: Element | null = null;
  let nodes: (Text | HTMLBRElement)[] = [];
  const look = () => {
    for (const range of inBlock(nodes, needle)) found.push(range);
    nodes = [];
  };
  while (texts.nextNode()) {
    const node = texts.currentNode;
    if (!(node instanceof Text || node instanceof HTMLBRElement)) continue;
    const its = blockOf(node);
    if (its !== block) look();
    block = its;
    nodes.push(node);
  }
  look();
  return found;
}

const textOf = (node: Text | HTMLBRElement) => (node instanceof Text ? node.data : "\n");

function inBlock(nodes: (Text | HTMLBRElement)[], needle: string): Range[] {
  const raw = nodes.map(textOf).join("");
  if (!folded(raw).includes(needle)) return [];
  const units: Unit[] = [];
  let text = "";
  let lines = 0;
  for (const node of nodes) {
    let start = 0;
    for (const letter of textOf(node)) {
      const end = start + letter.length;
      if (isSpace(letter)) {
        lines = text && isSpace(text.at(-1)!) ? lines + Number(letter === "\n") : Number(letter === "\n");
        const space = lines > 1 ? "\n" : " ";
        if (text && isSpace(text.at(-1)!)) {
          text = text.slice(0, -1) + space;
          units[units.length - 1]!.end = units.at(-1)!.node === node ? end : units.at(-1)!.end;
        } else {
          text += space;
          units.push({ node, start, end });
        }
      } else {
        for (const unit of letter.toLowerCase().split("")) {
          text += unit;
          units.push({ node, start, end });
        }
      }
      start = end;
    }
  }
  const found: Range[] = [];
  for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
    const [first, last] = [units[at]!, units[at + needle.length - 1]!];
    const range = document.createRange();
    range.setStart(first.node, first.start);
    range.setEnd(last.node, last.end);
    found.push(range);
  }
  return found;
}
