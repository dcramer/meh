import assert from "node:assert/strict";
import { test } from "node:test";
import type { Tell } from "../../src/proto.ts";
import { tells } from "../from-rust.ts";
import { frame, hostForTests } from "./host.ts";

const host = hostForTests();

const AROUND_ONE_BLOCK = new Set<Tell["tell"]>(["start", "only", "look", "names", "computer", "inset", "covered", "choose", "pullRequest", "subthreads", "held"]);

const hearsAll = async (all: Tell[], isOneBlock: boolean) => {
  const { tab } = await host.open("finished", { isOneBlock });
  for (const told of all) await tab.run(`meh.hear(${JSON.stringify(told)}); ${frame} document.dispatchEvent(new Event("visibilitychange")); ${frame}`);
  const broke = await tab.run<object[]>(`return posted.filter((said) => said.call === "broke")`);
  assert.deepEqual([...tab.errors, ...broke], []);
};

test("a page with a thread hears each thing Rust can tell it, and can be hidden after any", () => hearsAll(tells.filter(({ tell }) => tell !== "only"), false));

test("a page with one block hears each thing it's told, and can be hidden after any", () => hearsAll(tells.filter(({ tell }) => AROUND_ONE_BLOCK.has(tell)), true));

test("a covered page can't be clicked until it's uncovered", async () => {
  const { tab } = await host.open("finished");
  const hits = (covered: boolean) =>
    tab.run<string>(`meh.hear({ tell: "covered", covered: ${covered} }); ${frame} return document.elementFromPoint(innerWidth / 2, 60).tagName`);
  const before = await tab.run<string>("return document.elementFromPoint(innerWidth / 2, 60).tagName");
  assert.notEqual(before, "HTML");
  assert.equal(await hits(true), "HTML");
  assert.equal(await hits(false), before);
});
