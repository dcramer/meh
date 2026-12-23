import type { Send } from "./markdown-view.ts";
import type { Apart } from "./picture.ts";
import type { Comes, Id } from "./proto.ts";

let open: { blob: Id; heard: (comes: Comes) => void } | null = null;

export function bringOriginal(send: Send, { blob, mark, bytes }: Apart, again: boolean, heard: (comes: Comes) => void) {
  open = { blob, heard };
  send({ call: "bringPicture", blob, ...(mark ? { mark } : {}), bytes, again });
}

export function leaveOriginal(send: Send) {
  if (!open) return;
  open = null;
  send({ call: "leavePicture" });
}

export function originalComes(blob: Id, comes: Comes) {
  if (open?.blob === blob) open.heard(comes);
}
