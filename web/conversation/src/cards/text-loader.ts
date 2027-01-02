import { Arrival, read } from "../media-loader.ts";
import { el } from "../dom.ts";
import { whenIdle } from "../idle-queue.ts";
import { blobUrl, redraw } from "../media-store.ts";
import { whenSeen } from "../image-loader.ts";
import type { Files, Its, Most } from "./component.ts";

const DRAWN_AT_ONCE = 20_000;

export function fromWords({ data, mark }: Files, { cleared }: Pick<Its, "cleared">, draw: (text: string) => Node): HTMLElement {
  const line = el("p", { class: "still" }, "Loading.");
  const box = el("div", { class: "preview" }, line);
  const drawNow = (text: string) => box.replaceChildren(draw(text));
  if ("blob" in data) {
    const at = blobUrl(data, mark);
    const here = async () => {
      const text = await (await read(at))?.text().catch(() => null);
      if (typeof text === "string") whenIdle(() => drawNow(text));
      return typeof text === "string";
    };
    whenSeen(box, () => new Arrival(line).start({ at, bytes: data.blob.bytes }, { here, cleared: () => redraw(cleared) }));
    return box;
  }
  const text = "text" in data ? data.text : decode(data.base64);
  if (text.length < DRAWN_AT_ONCE) drawNow(text);
  else whenIdle(() => drawNow(text));
  return box;
}

function decode(base64: string): string {
  try {
    return new TextDecoder().decode(Uint8Array.from(atob(base64), (char) => char.charCodeAt(0)));
  } catch {
    return "";
  }
}

export function drawFirstLines(whole: string, most: Most, draw: (text: string) => HTMLElement): HTMLElement {
  const text = whole.replace(/\n$/, "");
  const lines = text.split("\n", most.lines + 1);
  if (lines.length <= most.lines) return draw(text);
  const node = draw(lines.slice(0, most.lines).join("\n"));
  node.dataset.cut = `These are the first ${most.lines} lines.`;
  return node;
}
