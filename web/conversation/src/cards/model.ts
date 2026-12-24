import { apart } from "../picture.ts";
import { AppFrame, type Speaks } from "./app.ts";
import type { Component, Files } from "./component.ts";
import { CARD } from "./says.ts";

export const model: Component<Files> = {
  has: "line",
  opensAnywhere: true,
  draws(block, its) {
    const { data, mime, uri } = block;
    const { frames, name } = its;
    const from = apart(block);
    const at = frames.around.frames();
    const holds = from ? { at: from.light, bytes: 0 } : "base64" in data && data.base64;
    const speaks: Speaks = {
      title: name,
      address: at && `${at}model`,
      isOurs: true,
      needs: [],
      file: holds ? { uri, mime, from: holds } : null,
      given: { input: {}, result: { content: [], _meta: { [CARD]: { name, file: uri } } } },
    };
    return frames.show(new AppFrame(its, speaks, from && { of: block, opens: "Turn in 3D", icon: "turns" }));
  },
};
