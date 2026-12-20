import type { IconName } from "./dom.ts";
import type { PrStatus, Tone } from "./proto.ts";

export const PR: Record<PrStatus, { icon: IconName; tone: Tone; says: string }> = {
  conflicts: { icon: "git-merge-conflict", tone: "failed", says: "Has conflicts" },
  checks_fail: { icon: "git-pull-request", tone: "failed", says: "Checks failed" },
  changes_requested: { icon: "git-pull-request", tone: "failed", says: "Changes requested" },
  dropped: { icon: "git-pull-request", tone: "failed", says: "Dropped from the merge queue" },
  draft: { icon: "git-pull-request-draft", tone: "quiet", says: "Draft" },
  checks_run: { icon: "git-pull-request", tone: "quiet", says: "Checks are running" },
  in_review: { icon: "git-pull-request", tone: "quiet", says: "Waiting for review" },
  blocked: { icon: "git-pull-request", tone: "quiet", says: "Blocked by branch rules" },
  open: { icon: "git-pull-request", tone: "quiet", says: "Open" },
  merges_itself: { icon: "git-pull-request-arrow", tone: "open", says: "Merges when it's ready" },
  queued: { icon: "git-pull-request-arrow", tone: "queued", says: "In the merge queue" },
  ready: { icon: "git-pull-request", tone: "open", says: "Ready to merge" },
  behind: { icon: "git-pull-request", tone: "open", says: "Behind its base branch" },
  merged: { icon: "git-merge", tone: "merged", says: "Merged" },
  closed: { icon: "git-pull-request-closed", tone: "quiet", says: "Closed" },
};
