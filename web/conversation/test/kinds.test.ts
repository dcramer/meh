import assert from "node:assert/strict";
import { test } from "node:test";
import examples from "../../../crates/meh-proto/tests/cards.json" with { type: "json" };
import { kindOfFile, mimeOf } from "../src/cards/mime.ts";

test("each file is the kind that meh says too", () => {
  for (const { type, uri, is_words, kind } of examples) assert.equal(kindOfFile(type, uri, is_words), kind, `${type} ${uri}`);
});

test("known file endings map to their mime types", () => {
  for (const [uri, mime] of [
    ["seventh-pair-compare.jpg", "image/jpeg"],
    ["file:///tmp/A.PNG", "image/png"],
    ["logo.svg", "image/svg+xml"],
    ["pawn.glb", "model/gltf-binary"],
    ["clip.wav", "audio/wav"],
    ["trailer.mp4", "video/mp4"],
    ["demo.mov", "video/quicktime"],
    ["screen.webm", "video/webm"],
    ["report.html?v=1", "text/html"],
    ["notes.md#top", "text/markdown"],
    ["flow.mmd", "text/vnd.mermaid"],
    ["data.csv", "text/csv"],
    ["archive.zip", null],
    ["dir.png/noext", null],
  ] as const) {
    assert.equal(mimeOf(uri), mime, uri);
  }
});
