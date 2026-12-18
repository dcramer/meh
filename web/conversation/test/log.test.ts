import assert from "node:assert/strict";
import { test } from "node:test";
import { Log } from "../src/log.ts";
import type { Event, Summary } from "../src/proto.ts";

const note = (seq: number): Event => ({ seq, at_ms: seq, kind: "note", text: String(seq) });
const skipped = (seq: number, last: number): Event => ({ seq, at_ms: seq, kind: "skipped", last, steps: 1, failed: 0 });
const seqs = (log: Log) => log.events.map((event) => event.seq);
const upTo = (seq: number) => ({ seq }) as Summary;

test("events in order are all shown and nothing is missing", () => {
  const log = new Log();
  assert.equal(log.add([note(1), note(2)], upTo(2)).length, 2);
  assert.deepEqual(seqs(log), [1, 2]);
  assert.equal(log.missingAfter, null);
});

test("events after a gap wait, and the gap is reported", () => {
  const log = new Log();
  log.add([note(1), note(2)]);
  assert.deepEqual(log.add([note(5), note(4)]), []);
  assert.deepEqual(seqs(log), [1, 2]);
  assert.equal(log.missingAfter, 2);
  assert.equal(log.add([note(3)]).length, 3);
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
  assert.deepEqual(log.add([{ ...note(1), at_ms: 99 }, note(2)]), []);
  assert.deepEqual(log.events.map((event) => event.at_ms), [1, 2]);
});

test("what was left out counts as here, and goes on after it", () => {
  const log = new Log([note(5), skipped(6, 9), note(10)]);
  assert.equal(log.first, 5);
  assert.deepEqual(log.add([note(11)], upTo(11)).length, 1);
  assert.equal(log.missingAfter, null);
  assert.deepEqual([4, 5, 7, 9, 10, 12].map((seq) => log.at(seq)?.seq ?? null), [null, 5, 6, 6, 10, null]);
});

test("a whole turn takes the place of its outline", () => {
  const log = new Log([note(5), skipped(6, 9), note(10), note(11)]);
  assert.equal(log.put([5, 6, 7, 8, 9, 10].map(note)), true);
  assert.deepEqual(seqs(log), [5, 6, 7, 8, 9, 10, 11]);
  assert.equal(log.at(7)!.kind, "note");
});

test("older turns go before the rest, but not past a gap", () => {
  const log = new Log([note(5)]);
  assert.equal(log.put([note(1), note(2)]), false);
  assert.equal(log.put([note(3), note(4)]), true);
  assert.equal(log.put([skipped(1, 2)]), true);
  assert.deepEqual(seqs(log), [1, 3, 4, 5]);
  assert.equal(log.first, 1);
});

test("what came after a turn was asked for waits for its own event", () => {
  const log = new Log([note(1), note(2)]);
  assert.equal(log.put([note(1), note(2), note(3)]), true);
  assert.deepEqual(seqs(log), [1, 2]);
});
