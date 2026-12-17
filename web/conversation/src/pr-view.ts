import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import type { PrCard } from "./proto.ts";
import { count } from "./time.ts";
import { initial, repository } from "./words.ts";

export function drawPr({ number, url, title, state, size, trouble }: PrCard, send: Send): HTMLElement {
  return el(
    "button",
    { class: `pr is-${state}`, title: trouble ? `${url}\n${initial(trouble)}` : url, onclick: () => send({ call: "openLink", url }) },
    icon(state === "open" ? "pull" : state),
    el("span", { class: "title" }, title || `Pull request #${number}`),
    el(
      "span",
      { class: "facts" },
      el("span", {}, el("span", { class: "spare" }, repository(url)), `#${number}`),
      size && el("span", {}, el("span", { class: "added" }, `+${size.added}`), " ", el("span", { class: "removed" }, `−${size.removed}`)),
      size && el("span", { class: "spare" }, count(size.files, "file")),
    ),
    el("span", { class: "status" }, initial(state)),
  );
}
