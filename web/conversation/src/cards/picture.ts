import type { Block } from "../proto.ts";
import { drawWholePicture } from "../viewer.ts";
import type { Component, Files } from "./component.ts";

export const picture: Component<Files | Extract<Block, { type: "image" }>> = {
  draws: () => null,
  whole: (block, { ref, send, path }) => drawWholePicture({ block, ref }, send, path),
};
