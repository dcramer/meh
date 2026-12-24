import { Arrival } from "../arrival.ts";
import { el } from "../dom.ts";
import { address, redraw } from "../missing.ts";
import { whenSeen } from "../picture.ts";
import type { Block } from "../proto.ts";
import type { Component, Files } from "./component.ts";

export const sound: Component<Files | Extract<Block, { type: "audio" }>> = {
  draws({ mime, data, mark }, { cleared }) {
    const audio = el("audio");
    audio.controls = true;
    audio.preload = "metadata";
    const from = address(mime, data, mark);
    const line = el("p", { class: "still" });
    const box = el("div", { class: "preview" }, audio, line);
    if (!("blob" in data)) audio.src = from;
    else {
      const { bytes } = data.blob;
      const here = () => ((audio.src = from), true);
      whenSeen(box, () => new Arrival(line).start({ at: from, bytes }, { here, cleared: () => redraw(cleared) }));
    }
    return box;
  },
};
