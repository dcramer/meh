import assert from "node:assert/strict";
import { test } from "node:test";
import { until } from "../../../scripts/until.mjs";
import { film } from "../video_stream.mjs";

const browser = (encodes) => {
  const asked = [];
  const answers = {
    "Target.createTarget": () => ({ targetId: "studio" }),
    "Target.getTargetInfo": () => ({ targetInfo: { type: "other" } }),
    "Target.attachToTarget": () => ({ sessionId: "studio" }),
    "Runtime.evaluate": () => ({ result: { objectId: "page" } }),
    "Runtime.callFunctionOn": (params) => {
      const [picture, whole] = params.arguments.map(({ value }) => value);
      asked.push({ picture, whole });
      return { result: { value: encodes(asked.length) } };
    },
  };
  return { asked, ask: async (method, params) => answers[method]?.(params) ?? {} };
};

test("a picture that the encoder leaves out comes later, also if nothing changes", async () => {
  const shown = [];
  const link = browser((count) => (count <= 4 ? [] : [{ video: "AAAA", whole: count === 5 }]));
  const its = film(link, { shows: (frame) => shown.push(frame), hasRoom: () => {}, fails: assert.fail });
  its.takes({ data: "a page", width: 1280, height: 800 });
  await until(() => shown.length > 1);
  its.close();
  assert.deepEqual(link.asked.slice(0, 6).map(({ picture }) => picture), ["a page", null, null, null, null, null]);
  assert.deepEqual(link.asked.slice(0, 6).map(({ whole }) => whole), [true, true, true, true, true, false]);
  assert.deepEqual(shown[0], { video: "AAAA", whole: true, width: 1280, height: 800 });
});

test("a change that the encoder leaves out comes later too", async () => {
  const shown = [];
  const link = browser((count) => (count > 1 && count <= 6 ? [] : [{ video: `${count}`, whole: count === 1 }]));
  const its = film(link, { shows: (frame) => shown.push(frame), hasRoom: () => {}, fails: assert.fail });
  its.takes({ data: "a page", width: 1280, height: 800 });
  await until(() => shown.length === 1);
  its.takes({ data: "changed", width: 1280, height: 800 });
  await until(() => shown.length > 1);
  its.close();
  assert.equal(shown[1].video, "7");
});
