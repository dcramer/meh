import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { waitForAnswer } from "../src/tools.ts";

const WAITING = { agent: 1, after: 2, receipt: "Sent.", history: "" };
beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

const waitOn = (hasAnswer: () => Promise<boolean>) => {
  const began = Date.now();
  const stopWaiting = async (_: unknown, __: unknown, isAnswered: boolean) => ({ text: `${isAnswered} after ${Math.round((Date.now() - began) / 1000)} s` });
  return waitForAnswer({ hasAnswer, stopWaiting } as any, { id: 1, generation: 1 }, WAITING);
};

it("gives an answer as soon as it's there", async () => {
  const began = Date.now();
  const reply = waitOn(async () => Date.now() - began >= 3_000);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(await reply).toEqual({ text: "true after 3 s" });
});

it("stops after 50 seconds, also when the board is too busy to say", async () => {
  const reply = waitOn(() => new Promise(() => {}));
  await vi.advanceTimersByTimeAsync(50_000);
  expect(await reply).toEqual({ text: "false after 50 s" });
  expect(vi.getTimerCount()).toBe(0);
});
