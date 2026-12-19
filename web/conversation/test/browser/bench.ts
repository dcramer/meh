import { spawn } from "node:child_process";
import { access } from "node:fs/promises";
import type { Measured } from "../../dev/bench.ts";
import { serve } from "../../dev/server.ts";
import { launch } from "./chrome.ts";
import { temporary } from "./temporary.ts";

export const BUDGETS = { open: 100, frame: 4, elements: 4000 };

const MINIBROWSER = process.env.MINIBROWSER ?? "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/MiniBrowser";

async function run(open: (url: string) => Promise<() => unknown>, path = "bench", ms = 180_000): Promise<Measured> {
  const server = await serve();
  const close = await open(`${server.url}${path}`).catch((error) => {
    server.close();
    throw error;
  });
  let late: ReturnType<typeof setTimeout> | undefined;
  try {
    const said = await Promise.race([
      server.measured,
      new Promise<never>((_, reject) => (late = setTimeout(() => reject(new Error("It never finished.")), ms))),
    ]);
    const measured = JSON.parse(said) as Measured | { error: string };
    if ("error" in measured) throw new Error(measured.error);
    return measured;
  } finally {
    clearTimeout(late);
    await close();
    server.close();
  }
}

export const inChrome = (path?: string) =>
  run(async (url) => {
    const chrome = await launch();
    const tab = await chrome.tab();
    await tab.size(1000, 800);
    await tab.send("Page.navigate", { url });
    return () => chrome.close();
  }, path);

const NEVER_ON_YOUR_SCREEN = { GDK_BACKEND: "x11", WAYLAND_DISPLAY: "" };

const inWebKit = () =>
  run(async (url) => {
    const folder = await temporary("meh-webkit-");
    const itsOwnFolders = { TMPDIR: folder.path, XDG_CACHE_HOME: folder.path, XDG_DATA_HOME: folder.path, XDG_CONFIG_HOME: folder.path };
    const browser = spawn("xvfb-run", ["-a", "-s", "-screen 0 1100x900x24", MINIBROWSER, url], {
      stdio: "ignore", detached: true, env: { ...process.env, ...NEVER_ON_YOUR_SCREEN, ...itsOwnFolders, WEBKIT_DISABLE_COMPOSITING_MODE: "1" },
    });
    folder.usedBy(browser, "SIGTERM");
    return () => folder.remove();
  });

const ms = (n: number) => n.toFixed(n < 10 ? 1 : 0);
const both = (script: number, layout: number) => `${ms(script).padStart(5)} + ${ms(layout).padEnd(5)}`;

function print(name: string, { opens, frames, elements, browser }: Measured) {
  console.log(`\n${name}, ${browser}\nMilliseconds of script + of layout it had to wait for\n`);
  console.log(`  ${"Opening".padEnd(44)}${"first time".padEnd(16)}${"again".padEnd(16)}elements`);
  for (const { what, first, again, elements } of opens) {
    console.log(`  ${what.padEnd(44)}${both(first.script, first.layout).padEnd(16)}${both(again.script, again.layout).padEnd(16)}${elements}`);
  }
  console.log(`\n  ${"One event or frame".padEnd(44)}${"average".padEnd(16)}${"middle".padEnd(16)}${"95%".padEnd(16)}${"most".padEnd(16)}of`);
  for (const { what, count, script, layout } of frames) {
    const columns = (["average", "middle", "nearly", "most"] as const).map((which) => both(script[which], layout[which]).padEnd(16));
    console.log(`  ${what.padEnd(44)}${columns.join("")}${count}`);
  }
  console.log(`\n  ${elements} elements after 200 turns and one of 200 steps`);
}

type Judged = { open: (one: Measured["opens"][number]) => number; frame: (one: Measured["frames"][number]) => number };
const AT_WORST: Judged = { open: ({ first }) => first.script, frame: ({ script }) => script.nearly };
export const USUALLY: Judged = { open: ({ again }) => again.script, frame: ({ script }) => script.middle };

export function over({ opens, frames, elements }: Measured, times = 1, judged = AT_WORST): string[] {
  return [
    ...opens.filter((one) => judged.open(one) > BUDGETS.open * times).map((one) => `Opening ${one.what} took ${ms(judged.open(one))} ms.`),
    ...frames.filter((one) => judged.frame(one) > BUDGETS.frame * times).map((one) => `${one.what} took ${ms(judged.frame(one))} ms.`),
    ...[...opens.map((one) => one.elements), elements].filter((n) => n > BUDGETS.elements * times).map((n) => `There were ${n} elements.`),
  ];
}

if (process.argv[1]?.endsWith("bench.ts")) {
  const chrome = await inChrome();
  print("Chrome", chrome);
  const wrong = over(chrome).map((what) => `Chrome: ${what}`);
  if (await access(MINIBROWSER).then(() => true, () => false)) {
    const webkit = await inWebKit();
    print("WebKitGTK", webkit);
    console.log("  Its clock counts whole milliseconds, so the averages say more than the rest.");
    wrong.push(...over(webkit).map((what) => `WebKitGTK: ${what}`));
  } else console.log(`\nWebKitGTK wasn't measured, because there's no ${MINIBROWSER}.`);
  console.log(wrong.length ? `\nOver budget:\n  ${wrong.join("\n  ")}` : "\nAll of it is within budget.");
  process.exitCode = wrong.length ? 1 : 0;
}
