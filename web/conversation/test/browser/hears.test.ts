import assert from "node:assert/strict";
import { test } from "node:test";
import type { Tell } from "../../src/proto.ts";
import { tells } from "../from-rust.ts";
import { frame, hostForTests } from "./host.ts";

const host = hostForTests();

const AROUND_ONE_BLOCK = new Set<Tell["tell"]>(["start", "only", "look", "names", "computer", "inset", "choose", "pullRequest", "subthreads", "held"]);

const hearsAll = async (all: Tell[], isOneBlock: boolean) => {
  const { tab } = await host.open("finished", { isOneBlock });
  for (const told of all) await tab.run(`meh.hear(${JSON.stringify(told)}); ${frame} document.dispatchEvent(new Event("visibilitychange")); ${frame}`);
  const broke = await tab.run<object[]>(`return posted.filter((said) => said.call === "broke")`);
  assert.deepEqual([...tab.errors, ...broke], []);
};

test("a page with a thread hears each thing Rust can tell it, and can be hidden after any", () => hearsAll(tells.filter(({ tell }) => tell !== "only"), false));

test("a page with one block hears each thing it's told, and can be hidden after any", () => hearsAll(tells.filter(({ tell }) => AROUND_ONE_BLOCK.has(tell)), true));
