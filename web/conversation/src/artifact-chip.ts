import { type IconName, el } from "./dom.ts";
import { linked } from "./links.ts";
import type { Send } from "./markdown-view.ts";
import { toned } from "./pr-view.ts";
import type { Fact, Made } from "./proto.ts";
import { initial } from "./formatters.ts";

export function drawMade({ title, icon, tone, says, more, facts, link }: Made, send: Send): HTMLElement {
  const mark = toned(icon as IconName, tone);
  mark.removeAttribute("aria-hidden");
  mark.setAttribute("role", "img");
  mark.setAttribute("aria-label", says);
  const thing = el(
    "button",
    { class: "thing", title: [says, link, more && initial(more)].filter(Boolean).join("\n") },
    mark,
    el("span", { class: "title" }, title),
    el("span", { class: "facts" }, ...facts.map(drawFact)),
  );
  return linked(thing, link, send);
}

function drawFact(fact: Fact): HTMLElement {
  if (fact.is === "lines") return el("span", {}, el("span", { class: "added" }, `+${fact.added}`), " ", el("span", { class: "removed" }, `−${fact.removed}`));
  if (!fact.words) return el("span", { class: "spare" }, fact.spare);
  return el("span", {}, fact.spare && el("span", { class: "spare" }, fact.spare), fact.words);
}
