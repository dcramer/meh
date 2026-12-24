import { apart } from "../picture.ts";
import { AppFrame, type Speaks } from "./app.ts";
import type { Component, Files } from "./component.ts";
import { previewIn } from "./framed.ts";
import { CARD } from "./says.ts";

export const model: Component<Files> = {
  has: () => "line",
  opensAnywhere: true,
  draws(block, its) {
    const { data, mime, uri } = block;
    const { frames, name } = its;
    const from = apart(block);
    const at = frames.around.frames();
    const speaks: Speaks = {
      title: name,
      address: at && `${at}model`,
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
