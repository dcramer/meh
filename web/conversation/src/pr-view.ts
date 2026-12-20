import { el, icon } from "./dom.ts";
import { PR } from "./items.ts";
import type { Send } from "./markdown-view.ts";
import type { PrCard, PullRequest } from "./proto.ts";
import { count } from "./time.ts";
import { initial, pullRequest, repository } from "./words.ts";

const ICONS = { draft: "draft", open: "pull", merged: "merged", closed: "closed" } as const;

function iconOf({ state, status }: Pick<PullRequest, "state" | "status">) {
  if (status === "conflicts") return "conflict";
  return status === "queued" || status === "merges_itself" ? "going" : ICONS[state];
}

export function prIcon(pr: Pick<PullRequest, "state" | "status">): SVGSVGElement {
  const drawn = icon(iconOf(pr));
  drawn.classList.add("of-pr", `tone-${PR[pr.status].tone}`);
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
