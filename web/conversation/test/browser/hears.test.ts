import assert from "node:assert/strict";
import { after, test } from "node:test";
import type { Tell } from "../../src/proto.ts";
import { tells } from "../from-rust.ts";
import { frame, start } from "./host.ts";

const host = await start();
after(() => host.close());

const AROUND_ONE_BLOCK = new Set<Tell["tell"]>(["start", "only", "theme", "names", "computer", "inset", "choose", "pullRequest", "subthreads", "held"]);

const hearsAll = async (all: Tell[]) => {
  const { tab } = await host.open("finished");
  for (const told of all) await tab.run(`meh.hear(${JSON.stringify(told)}); ${frame}`);
  const broke = await tab.run<object[]>(`return posted.filter((said) => said.call === "broke")`);
  assert.deepEqual([...tab.errors, ...broke], []);
};

test("a page with a thread hears each thing Rust can tell it", () => hearsAll(tells.filter(({ tell }) => tell !== "only")));

test("a page with one block hears each thing it's told", () => hearsAll(tells.filter(({ tell }) => AROUND_ONE_BLOCK.has(tell))));
