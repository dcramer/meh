import assert from "node:assert/strict";
import { after, test } from "node:test";
import type { Platform } from "../../src/proto.ts";
import { scenes } from "../../dev/scenes.ts";
import { FAULTS } from "./faults.ts";
import { start } from "./host.ts";
import { atRest } from "./rest.ts";
import { stretched } from "./stretched.ts";

const TALL_ENOUGH_FOR_ALL_OF_IT = 6000;
const WIDTHS = { desktop: [320, 520, 521, 1000], mobile: [280, 390, 744] };
const OPEN_EVERYTHING = `document.querySelectorAll("button[aria-expanded=false]:enabled").forEach((button) => button.click())`;

export async function everyStateFits(platform: Platform) {
  const widths = WIDTHS[platform];
  const host = await start();
  after(() => host.close());
  const states = Object.entries(scenes(Date.now())).filter(([, { events }]) => events.length < 1000);
  for (const [state] of states) {
    test(state, async () => {
      const faults: string[] = [];
      for (const [words, edit] of [["its own words", undefined], ["long words", stretched]] as const) {
        const { tab } = await host.open(state, { platform, edit, width: widths.at(-1), height: TALL_ENOUGH_FOR_ALL_OF_IT });
        await tab.run(`meh.hear({ tell: "inset", bottom: 96, joined: true }); ${atRest}`);
        const look = async (how: string) => {
          for (const fault of await tab.run<string[]>(FAULTS)) faults.push(`${how}, ${words}: ${fault}`);
        };
        await look("folded");
        await tab.run(OPEN_EVERYTHING);
        for (const width of widths) {
          await tab.size(width, TALL_ENOUGH_FOR_ALL_OF_IT);
          await tab.run(atRest);
          await look(`${width} wide`);
        }
        assert.deepEqual(tab.errors, []);
        await tab.close();
      }
      assert.deepEqual(faults, []);
    });
  }
}
