import { el, icon, type IconName } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { PR } from "./pr-status.ts";
import type { PrCard, PullRequest, Tone } from "./proto.ts";
import { count } from "./time.ts";
import { initial, pullRequest, repository } from "./words.ts";

export function prIconOf({ state, status }: Pick<PullRequest, "state" | "status">) {
  return PR[state === "draft" && status !== "conflicts" ? "draft" : status].icon;
}

export function prIcon(pr: Pick<PullRequest, "state" | "status">): SVGSVGElement {
  return toned(prIconOf(pr), PR[pr.status].tone);
}

export function toned(name: IconName, tone: Tone): SVGSVGElement {
  const drawn = icon(name);
  drawn.classList.add("of-pr", `tone-${tone}`);
  return drawn;
}

export function drawPr({ number, url, title, state, status, size, trouble }: PrCard, pr: PullRequest, send: Send): HTMLElement {
  const now = { ...pr, state, status: status ?? pr.status };
  const says = pullRequest(now);
  const mark = prIcon(now);
  mark.removeAttribute("aria-hidden");
  mark.setAttribute("role", "img");
  mark.setAttribute("aria-label", says);
  return el(
    "button",
    { class: "pr", title: [says, url, trouble && initial(trouble)].filter(Boolean).join("\n"), onclick: () => send({ call: "openLink", url }) },
    mark,
    el("span", { class: "title" }, title || `Pull request #${number}`),
    el(
      "span",
      { class: "facts" },
      el("span", {}, el("span", { class: "spare" }, repository(url)), `#${number}`),
      size && el("span", {}, el("span", { class: "added" }, `+${size.added}`), " ", el("span", { class: "removed" }, `−${size.removed}`)),
      size && el("span", { class: "spare" }, count(size.files, "file")),
    ),
  );
}
