const LEAST_TO_TAP_PX = 24;
const SQUEEZED = { px: 80, lines: 4, letters: 12 };

interface Box {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

function find(least: number, squeezed: typeof SQUEEZED): string[] {
  const found = new Set<string>();
  const css = (node: Element) => getComputedStyle(node);
  const isShown = (node: Element) => node.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  const above = function* (node: Element) {
    for (let at: Element | null = node; at && at !== document.documentElement; at = at.parentElement) yield at;
  };
  const name = (node: Element) => [...above(node)].slice(0, 3).reverse().map((at) => `${at.localName}${[...at.classList].map((one) => `.${one}`).join("")}`).join(" > ");
  const said = (text: string) => JSON.stringify(text.trim().slice(0, 30));

  const block = (node: Element) => [...above(node)].find((at) => css(at).display !== "inline")!;

  const clipped = (node: Element) => {
    const box: Box = { left: -Infinity, right: Infinity, top: -Infinity, bottom: Infinity };
    let scrollsSideways = false;
    let shortens = false;
    for (const at of above(node)) {
      const { overflowX, overflowY, textOverflow } = css(at);
      const { left, right, top, bottom } = at.getBoundingClientRect();
      if (textOverflow === "ellipsis") shortens = true;
      if (overflowX !== "visible") {
        if (/auto|scroll/.test(overflowX) && !at.matches(".scroll")) scrollsSideways = true;
        [box.left, box.right] = [Math.max(box.left, left), Math.min(box.right, right)];
      }
      if (overflowY !== "visible") [box.top, box.bottom] = [Math.max(box.top, top), Math.min(box.bottom, bottom)];
    }
    return { box, scrollsSideways, shortens };
  };

  const covers = (upper: Element, lower: Element, x: number, y: number) => {
    const hit = document.elementFromPoint(x, y);
    if (!hit || !upper.contains(hit) && !hit.contains(upper)) return false;
    return [...above(hit)].filter((at) => !at.contains(lower)).some((at) => css(at).backgroundColor !== "rgba(0, 0, 0, 0)");
  };

  if (document.documentElement.scrollWidth > innerWidth) found.add(`the page is ${document.documentElement.scrollWidth} wide`);
  for (const box of document.querySelectorAll(".scroll, .dock, .tray, .tray ul, .context, .options")) {
    if (box.scrollWidth > box.clientWidth) found.add(`${name(box)} scrolls sideways`);
  }

  const texts: { node: Text; by: Element; box: Box }[] = [];
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = walk.nextNode() as Text | null; node; node = walk.nextNode() as Text | null) {
    const by = node.parentElement!;
    if (!node.data.trim() || !isShown(by)) continue;
    const range = document.createRange();
    range.selectNodeContents(node);
    const lines = [...range.getClientRects()].filter(({ width, height }) => width > 0.5 && height > 0.5);
    if (!lines.length) continue;
    const { box, scrollsSideways, shortens } = clipped(by);
    const [left, right] = [Math.min(...lines.map((line) => line.left)), Math.max(...lines.map((line) => line.right))];
    const what = `${name(by)} ${said(node.data)}`;
    if (!scrollsSideways && (Math.min(right, box.right) > innerWidth + 0.5 || Math.max(left, box.left) < -0.5)) found.add(`outside: ${what}`);
    if (!scrollsSideways && !shortens && right > box.right + 1) found.add(`cut: ${what}`);
    const isSqueezed = lines.length >= squeezed.lines && block(by).clientWidth < squeezed.px && node.data.trim().length > squeezed.letters;
    if (isSqueezed) found.add(`squeezed: ${what}`);
    for (const line of lines) {
      const seen = { left: Math.max(line.left, box.left), right: Math.min(line.right, box.right), top: Math.max(line.top, box.top), bottom: Math.min(line.bottom, box.bottom) };
      if (seen.right - seen.left > 1 && seen.bottom - seen.top > 1) texts.push({ node, by, box: seen });
    }
  }

  texts.sort((a, b) => a.box.top - b.box.top);
  texts.forEach((one, i) => {
    for (let j = i + 1; j < texts.length && texts[j]!.box.top < one.box.bottom; j++) {
      const other = texts[j]!;
      if (one.node === other.node) continue;
      const [left, right] = [Math.max(one.box.left, other.box.left), Math.min(one.box.right, other.box.right)];
      const [top, bottom] = [Math.max(one.box.top, other.box.top), Math.min(one.box.bottom, other.box.bottom)];
      if (right - left <= 2 || bottom - top <= 5) continue;
      const [x, y] = [(left + right) / 2, (top + bottom) / 2];
      if (covers(one.by, other.by, x, y) || covers(other.by, one.by, x, y)) continue;
      found.add(`on top of each other: ${name(one.by)} ${said(one.node.data)} and ${name(other.by)} ${said(other.node.data)}`);
    }
  });

  if (!matchMedia("(pointer: coarse)").matches) return [...found];
  const controls = "button, [role=button], textarea, a, .link";
  const isInText = (node: Element) => {
    if (!css(node).display.startsWith("inline")) return false;
    return block(node.parentElement!).textContent!.trim().length > node.textContent!.trim().length;
  };
  for (const control of document.querySelectorAll(controls)) {
    if (!isShown(control) || isInText(control) || (control as HTMLButtonElement).disabled) continue;
    const { left, top, width, height } = control.getBoundingClientRect();
    const [x, y] = [left + width / 2, top + height / 2];
    const gets = (dx: number, dy: number) => document.elementFromPoint(x + dx, y + dy)?.closest(controls) === control;
    if (!gets(0, 0)) continue;
    const reach = least / 2 - 1;
    if (![[-reach, 0], [reach, 0], [0, -reach], [0, reach]].every(([dx, dy]) => gets(dx!, dy!))) found.add(`hard to tap: ${name(control)} ${said(control.textContent || (control as HTMLElement).title)}, ${Math.round(width)} by ${Math.round(height)}`);
  }
  return [...found];
}

export const FAULTS = `return (${find})(${LEAST_TO_TAP_PX}, ${JSON.stringify(SQUEEZED)})`;
