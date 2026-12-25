import { icon, type IconName } from "./dom.ts";
import { PR } from "./pr-status.ts";
import type { PullRequest, Tone } from "./proto.ts";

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
