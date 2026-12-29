import { apart } from "../image-loader.ts";
import { AppFrame, type Speaks } from "./app.ts";
import type { Component, Files } from "./component.ts";
import { previewIn } from "./iframe-card.ts";
import { CARD } from "./protocol.ts";

export const model: Component<Files> = {
  has: () => "line",
  opensAnywhere: true,
  draws(block, its) {
    const { data, mime, uri } = block;
    const { frames, name } = its;
    const from = apart(block);
    const speaks: Speaks = {
      title: name,
      page: { is: "model" },
      isOurs: true,
      needs: [],
      file: { uri, mime, data, at: from && { at: from.light, bytes: 0 } },
      given: { input: {}, result: { content: [], _meta: { [CARD]: { name, file: uri } } } },
    };
    const given = previewIn(block);
    const of = given ?? (from && block);
    return frames.show(new AppFrame(its, speaks, of && { of, isTheFile: !given, opens: "Turn in 3D", icon: "turns" }));
  },
};
