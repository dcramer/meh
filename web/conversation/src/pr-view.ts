import { el, icon } from "./dom.ts";
import { toneOf } from "./items.ts";
import type { Send } from "./markdown-view.ts";
import type { PrCard, PullRequest } from "./proto.ts";
import { count } from "./time.ts";
import { initial, pullRequest, repository } from "./words.ts";

const ICONS = { draft: "draft", open: "pull", merged: "merged", closed: "closed" } as const;

export function prIcon(pr: Pick<PullRequest, "state" | "checks" | "changes_requested">): SVGSVGElement {
  const drawn = icon(ICONS[pr.state]);
  drawn.classList.add("of-pr", `tone-${toneOf(pr)}`);
  return drawn;
}

export function drawPr({ number, url, title, state, size, trouble }: PrCard, pr: PullRequest, send: Send): HTMLElement {
  const now = { ...pr, state };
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
