// Takes a picture of every main state: node --experimental-strip-types test/browser/shots.ts <folder>

import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { sleep } from "./chrome.ts";
import { start } from "./host.ts";

const folder = process.argv[2] ?? "dist/shots";
await mkdir(folder, { recursive: true });
const host = await start();
try {
  for (const theme of ["dark", "light"] as const) {
    for (const [name, height] of [["finished", 900], ["question", 700], ["paused", 560], ["running", 760], ["everything", 4200]] as const) {
      const { tab, scene } = await host.open(name, { theme, height });
      if (scene.live) {
        const half = scene.live.text.slice(0, 250);
        await tab.run(`meh.live(${JSON.stringify({ live: "text", message: scene.live.message, append: half })})`);
      }
      await sleep(900);
      await tab.screenshot(join(folder, `${name}-${theme}.png`));
      if (tab.errors.length) console.log(name, tab.errors);
    }
  }
  const { tab } = await host.open("question", { width: 390, height: 760, edit: (scene) => (scene.summary.title = "Bump sqlx to 0.9") });
  await tab.run(`meh.reply("the password is hunter2")`);
  await sleep(300);
  await tab.screenshot(join(folder, "secret-phone-dark.png"));
  const open = await host.open("finished", { height: 1100 });
  await open.tab.run(`document.querySelectorAll(".log .link[aria-expanded]").forEach((b) => b.click()); document.querySelectorAll(".steps .link[aria-expanded]").forEach((b) => b.click())`);
  await sleep(900);
  await open.tab.screenshot(join(folder, "steps-dark.png"));
} finally {
  await host.close();
}
