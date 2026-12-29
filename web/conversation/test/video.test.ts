import assert from "node:assert/strict";
import { test } from "node:test";
import {
  AbrPicker,
  type StreamVariant,
  initialRungIndex,
  resetSessionBandwidth,
} from "../src/media/abr.ts";
import {
  formatAudioType,
  formatDuration,
  formatRate,
  formatTimestamp,
  nextPlaybackRate,
} from "../src/media/format.ts";

const LADDER: StreamVariant[] = [
  { id: "360p", label: "360p", width: 640, height: 360, bandwidth: 900_000, codecs: "avc1.4d401e,mp4a.40.2" },
  { id: "480p", label: "480p", width: 854, height: 480, bandwidth: 1_628_000, codecs: "avc1.4d401f,mp4a.40.2" },
  { id: "720p", label: "720p", width: 1280, height: 720, bandwidth: 3_328_000, codecs: "avc1.64001f,mp4a.40.2" },
  { id: "source", label: "1080p", width: 1920, height: 1080, bandwidth: 6_128_000, codecs: "avc1.64002a,mp4a.40.2" },
];

test("initial rung starts fast at or below 2 Mbps and warm-starts when link speed is known", () => {
  assert.equal(initialRungIndex(LADDER), 1);
  assert.equal(initialRungIndex([LADDER[3]!]), 0);
  assert.equal(initialRungIndex(LADDER, 10_000_000), 3);
  assert.equal(initialRungIndex(LADDER, 600_000), 0);
});

test("ABR steps up with hysteresis, drops immediately on congestion, and shares session bandwidth", () => {
  resetSessionBandwidth();
  const picker = new AbrPicker(LADDER);
  assert.equal(picker.pick(LADDER).id, "480p");

  picker.record(2_500_000, 1000);
  assert.equal(picker.pick(LADDER).id, "source");

  const nextCard = new AbrPicker(LADDER);
  assert.equal(nextCard.pick(LADDER).id, "source");

  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  picker.record(187_500, 1000);
  assert.equal(picker.pick(LADDER).id, "360p");

  picker.setManual("720p", LADDER);
  assert.equal(picker.pick(LADDER).id, "720p");

  picker.setManual(null, LADDER);
  assert.equal(picker.pick(LADDER).id, "360p");

  const staleSeedIgnored = new AbrPicker(LADDER, 12_000_000);
  assert.equal(staleSeedIgnored.pick(LADDER).id, "360p");

  resetSessionBandwidth();
  const freshSeedUsed = new AbrPicker(LADDER, 12_000_000);
  assert.equal(freshSeedUsed.pick(LADDER).id, "source");
  resetSessionBandwidth();
});

test("formats durations, timestamps, and playback rates cleanly", () => {
  assert.equal(formatDuration(0), "");
  assert.equal(formatDuration(Number.NaN), "");
  assert.equal(formatDuration(30), "0:30");
  assert.equal(formatDuration(125.4), "2:05");
  assert.equal(formatDuration(3661), "1:01:01");

  assert.equal(formatTimestamp(0), "0:00");
  assert.equal(formatTimestamp(-5), "0:00");
  assert.equal(formatTimestamp(Number.NaN), "0:00");
  assert.equal(formatTimestamp(65), "1:05");

  assert.equal(nextPlaybackRate(1), 1.25);
  assert.equal(nextPlaybackRate(1.25), 1.5);
  assert.equal(nextPlaybackRate(1.5), 2);
  assert.equal(nextPlaybackRate(2), 0.75);
  assert.equal(nextPlaybackRate(0.75), 1);
  assert.equal(formatRate(1.25), "1.25×");
  assert.equal(formatAudioType("audio/mpeg"), "MP3");
  assert.equal(formatAudioType("audio/mp4"), "M4A");
  assert.equal(formatAudioType("audio/x-wav"), "WAV");
});
