import assert from "node:assert/strict";
import { test } from "node:test";
import { Log } from "../src/log.ts";
import type { Event, Summary } from "../src/proto.ts";

const note = (seq: number): Event => ({ seq, at_ms: seq, kind: "note", text: String(seq) });
const seqs = (log: Log) => log.events.map((event) => event.seq);
const upTo = (seq: number) => ({ seq }) as Summary;

test("events in order are all shown and nothing is missing", () => {
  const log = new Log();
  assert.equal(log.add([note(1), note(2)], upTo(2)), true);
  assert.deepEqual(seqs(log), [1, 2]);
  assert.equal(log.missingAfter, null);
});

test("events after a gap wait, and the gap is reported", () => {
  const log = new Log();
  log.add([note(1), note(2)]);
  assert.equal(log.add([note(5), note(4)]), false);
  assert.deepEqual(seqs(log), [1, 2]);
  assert.equal(log.missingAfter, 2);
  assert.equal(log.add([note(3)]), true);
  assert.deepEqual(seqs(log), [1, 2, 3, 4, 5]);
  assert.equal(log.missingAfter, null);
});

test("a second gap is reported after the first is filled", () => {
  const log = new Log();
  log.add([note(1), note(3), note(6)]);
  assert.equal(log.missingAfter, 1);
  log.add([note(2)]);
  assert.deepEqual(seqs(log), [1, 2, 3]);
  assert.equal(log.missingAfter, 3);
});

test("a summary that is ahead of the events is a gap too", () => {
  const log = new Log();
  log.add([note(1)], upTo(4));
  assert.equal(log.missingAfter, 1);
});

test("a thread that doesn't start at 1 asks for the beginning", () => {
  const log = new Log();
  log.add([note(7)]);
  assert.equal(log.missingAfter, 0);
});

test("a repeated event changes nothing", () => {
  const log = new Log();
  log.add([note(1), note(2)]);
  assert.equal(log.add([{ ...note(1), at_ms: 99 }, note(2)]), false);
  assert.deepEqual(log.events.map((event) => event.at_ms), [1, 2]);
});
