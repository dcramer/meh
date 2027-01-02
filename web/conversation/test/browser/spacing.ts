const MAY_BE_OFF_PX = 2.5;

interface Edges {
  top: number;
  bottom: number;
}

interface Gap {
  above: Element;
  below: Element;
  px: number;
}

function look(off: number): { gaps: Gap[]; faults: string[] } {
  const UNDER_TEXT_PX = 5;
  const TITLES = ".about > .name, .subthread .title, .task .title, .automation-finding-name";
  const gaps: Gap[] = [];
  const faults: string[] = [];
  const css = (node: Element) => getComputedStyle(node);
  const px = (name: string) => parseFloat(css(document.documentElement).getPropertyValue(name));
  const [related, group, padding] = [px("--related-gap"), px("--group-gap"), px("--padding")];
  const isShown = (node: Element) => node.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  const canvas = document.createElement("canvas").getContext("2d")!;

  const isBox = (node: Element) => {
    const { borderTopWidth, borderLeftWidth, backgroundColor } = css(node);
    const { width, height } = node.getBoundingClientRect();
    if (width < 8 || height < 14 || node.matches("code, mark, kbd")) return false;
    return (parseFloat(borderTopWidth) > 0 && parseFloat(borderLeftWidth) > 0) || backgroundColor !== "rgba(0, 0, 0, 0)" || node.matches("img, video, iframe, .tile, .tablebox");
  };

  const letters = (text: Text): (Edges & { left: number })[] => {
    const range = document.createRange();
    range.selectNodeContents(text);
    const { fontWeight, fontSize, fontFamily } = css(text.parentElement!);
    canvas.font = `${fontWeight} ${fontSize} ${fontFamily}`;
    const { fontBoundingBoxAscent, actualBoundingBoxAscent } = canvas.measureText("H");
    return [...range.getClientRects()].filter(({ width }) => width > 0.5).map(({ top, left }) => {
      const bottom = top + fontBoundingBoxAscent;
      return { top: bottom - actualBoundingBoxAscent, bottom, left };
    });
  };

  const seen = (block: Element): Edges | null => {
    const button = block.matches(".line") && block.querySelector(":scope > div > .button");
    if (button && isShown(button)) return block.getBoundingClientRect();
    const all: Edges[] = [];
    const visit = (node: Node, clip: number) => {
      if (node instanceof Text) {
        if (node.data.trim()) all.push(...letters(node).filter(({ top }) => top < clip));
        return;
      }
      if (!(node instanceof Element) || !isShown(node) || node.matches(".stamp, .glimpses")) return;
      const box = node.getBoundingClientRect();
      if (node.matches("blockquote")) {
        all.push({ top: box.top + 2, bottom: box.bottom - 2 });
        return;
      }
      if (node.matches("h2, h3") && parseFloat(css(node).borderBottomWidth)) all.push({ top: Infinity, bottom: box.bottom });
      if (isBox(node)) {
        all.push({ top: box.top, bottom: Math.min(box.bottom, clip) });
        return;
      }
      if (node.matches(".latest-note, .now-thought")) all.push({ top: Infinity, bottom: box.bottom - UNDER_TEXT_PX });
      const inside = css(node).overflowY === "visible" ? clip : Math.min(clip, box.bottom);
      for (const child of node.childNodes) visit(child, inside);
    };
    visit(block, Infinity);
    return all.length ? { top: Math.min(...all.map(({ top }) => top)), bottom: Math.max(...all.map(({ bottom }) => bottom)) } : null;
  };

  const name = (block: Element) => `${[...block.classList].join(".")} ${JSON.stringify(block.textContent!.trim().slice(0, 24))}`;
  const isMessage = (block: Element) => block.matches(".you, .theirs");
  const asks = (block: Element) => !!block.querySelector(":scope > :is(.question, .permission, .automation-finding)");
  let above: { block: Element; edges: Edges } | null = null;
  for (const block of document.querySelectorAll("main .entry:not(.stamped)")) {
    const edges = isShown(block) ? seen(block) : null;
    if (!edges) continue;
    if (above) {
      const stamp = block.previousElementSibling?.matches(".stamped") ? block.previousElementSibling : block;
      const isGroup = isMessage(block) || isMessage(above.block) || (asks(block) ? !asks(above.block) : stamp.classList.contains("starts-group"));
      const wanted = isGroup ? group : related;
      const px = Math.round((edges.top - above.edges.bottom) * 10) / 10;
      const isRight = Math.abs(px - wanted) <= off;
      if (!isRight) faults.push(`${px} px, not ${wanted}, between ${name(above.block)} and ${name(block)}`);
      gaps.push({ above: above.block, below: block, px: isRight ? wanted : px });
    }
    above = { block, edges };
  }

  const firstText = (box: Element) => {
    const walk = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
    for (let node = walk.nextNode() as Text | null; node; node = walk.nextNode() as Text | null) {
      if (node.data.trim() && isShown(node.parentElement!)) return letters(node)[0];
    }
  };
  const rows = ".card-head, .card-button:not(.screen), .made > button, .permission, .automation-finding, :is(.going, .subthreads) > li, .plan > li";
  for (const row of document.querySelectorAll(`main :is(${rows})`)) {
    if (!isShown(row)) continue;
    const box = row.closest(".card, .going, .subthreads, .plan") ?? row;
    for (const part of [row, ...row.querySelectorAll(".permission-title, .automation-finding-name, .automation-finding-summary")]) {
      const text = firstText(part);
      if (!text) continue;
      const at = text.left - box.getBoundingClientRect().left;
      if (![padding, padding + 22].some((column) => Math.abs(at - column) <= off)) faults.push(`words start ${Math.round(at * 10) / 10} px into ${name(part)}`);
    }
  }
  for (const title of document.querySelectorAll(`main :is(${TITLES})`)) {
    if (isShown(title) && css(title).fontSize !== "14px") faults.push(`a title of ${css(title).fontSize}: ${name(title)}`);
  }
  return { gaps, faults };
}

const LOOK = `(${look})(${MAY_BE_OFF_PX})`;

export const SPACING_FAULTS = `return ${LOOK}.faults`;

export const VISIBLE_GAPS = `
  const is = ({ classList }) => ["you", "theirs", "fold", "made", "now-line", "agent", "did"].find((name) => classList.contains(name)) ?? "other";
  return ${LOOK}.gaps.filter(({ below }) => below.closest(".log")).map(({ above, below, px }) => is(above) + " " + is(below) + " " + px)`;

export const gapAbove = (selector: string) => `
  const block = document.querySelector(${JSON.stringify(selector)}).closest(".entry");
  return ${LOOK}.gaps.find(({ below }) => below === block)?.px`;
