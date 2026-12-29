import assert from "node:assert/strict";
import { test } from "node:test";
import { AbrPicker, type VideoVariant, formatDuration, initialRungIndex } from "../src/cards/video-hls.ts";

const LADDER: VideoVariant[] = [
  { id: "360p", label: "360p", width: 640, height: 360, bandwidth: 900_000, codecs: "avc1.4d401e,mp4a.40.2" },
  { id: "480p", label: "480p", width: 854, height: 480, bandwidth: 1_628_000, codecs: "avc1.4d401f,mp4a.40.2" },
  { id: "720p", label: "720p", width: 1280, height: 720, bandwidth: 3_328_000, codecs: "avc1.64001f,mp4a.40.2" },
  { id: "source", label: "1080p", width: 1920, height: 1080, bandwidth: 6_128_000, codecs: "avc1.64002a,mp4a.40.2" },
];

test("initial rung starts fast at or below 2 Mbps", () => {
  assert.equal(initialRungIndex(LADDER), 1);
  assert.equal(initialRungIndex([LADDER[3]!]), 0);
});

test("ABR steps up with hysteresis and drops immediately on slow segments", () => {
  const picker = new AbrPicker(LADDER);
  assert.equal(picker.pick(LADDER).id, "480p");

  picker.record(2_500_000, 1000);
  assert.equal(picker.pick(LADDER).id, "source");

  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  assert.equal(picker.pick(LADDER).id, "360p");

  picker.setManual("720p", LADDER);
  assert.equal(picker.pick(LADDER).id, "720p");

  picker.setManual(null, LADDER);
  assert.equal(picker.pick(LADDER).id, "360p");
});

test("formats video durations cleanly", () => {
  assert.equal(formatDuration(0), "");
  assert.equal(formatDuration(Number.NaN), "");
  assert.equal(formatDuration(30), "0:30");
  assert.equal(formatDuration(125.4), "2:05");
  assert.equal(formatDuration(3661), "1:01:01");
});
