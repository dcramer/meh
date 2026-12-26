import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { BUILDS, guess, look } from "./download.js";

const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";
const chip = (architecture) => ({ getHighEntropyValues: async () => ({ architecture }) });

const SEEN = [
  ["Chrome on Apple silicon", { userAgent: `${MAC} Chrome/143`, userAgentData: chip("arm") }, "mac-arm64", false],
  ["Chrome on an Intel Mac", { userAgent: `${MAC} Chrome/143`, userAgentData: chip("x86") }, "mac-x64", false],
  ["Safari on any Mac", { userAgent: `${MAC} Version/26 Safari/605`, maxTouchPoints: 0 }, "mac-arm64", false],
  ["Windows", { userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/143", userAgentData: chip("arm") }, "windows-x64", false],
  ["Firefox on Linux", { userAgent: "Mozilla/5.0 (X11; Linux x86_64; rv:145.0) Firefox/145" }, "linux-x64", false],
  ["Firefox on Linux, arm64", { userAgent: "Mozilla/5.0 (X11; Linux aarch64; rv:145.0) Firefox/145" }, "linux-arm64", false],
  ["Chrome on Linux, which always says x86_64", { userAgent: "Mozilla/5.0 (X11; Linux x86_64) Chrome/143", userAgentData: chip("arm") }, "linux-arm64", false],
  ["iPhone", { userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X)", maxTouchPoints: 5 }, "mac-arm64", true],
  ["iPad, which says it's a Mac", { userAgent: `${MAC} Version/26 Safari/605`, maxTouchPoints: 5 }, "mac-arm64", true],
  ["Android", { userAgent: "Mozilla/5.0 (Linux; Android 16) Chrome/143", userAgentData: chip("") }, "windows-x64", true],
];

for (const [name, navigator, build, phone] of SEEN) {
  test(name, async () => {
    assert.equal(await look(navigator), build);
    assert.equal(guess(navigator).phone, phone);
    assert.ok(BUILDS[build]);
  });
}

test("a browser that won't say which chip", async () => {
  const userAgentData = { getHighEntropyValues: () => Promise.reject(new Error("no")) };
  assert.equal(await look({ userAgent: `${MAC} Chrome/143`, userAgentData }), "mac-arm64");
});

test("a gateway finds releases, nightlies and the notice of each", async () => {
  const { redirects } = JSON.parse(await readFile(new URL("../vercel.json", import.meta.url), "utf8"));
  const lead = (path) => {
    for (const { source, destination } of redirects) {
      const found = path.match(new RegExp(`^${source.replace("/:version(", "/(").replace("/:file", "/([^/]+)")}$`));
      if (found) return destination.replace(":version", found[1]).replace(":file", found[2]);
    }
    return null;
  };
  const github = "https://github.com/dcramer/meh/releases/download";
  assert.equal(lead("/releases/0.1.2/release.txt"), `${github}/v0.1.2/release.txt`);
  assert.equal(lead("/releases/0.1.2-dev.1500/release.txt"), `${github}/v0.1.2-dev.1500/release.txt`);
  assert.equal(lead("/releases/nightly/notice"), "https://raw.githubusercontent.com/dcramer/meh/nightly-notice/notice");
  assert.equal(lead("/releases/notice"), "https://raw.githubusercontent.com/dcramer/meh/release-notice/notice");
});

test("every download leads to a file the release has, or on Linux to the command", async () => {
  const read = (path) => readFile(new URL(path, import.meta.url), "utf8");
  const { redirects } = JSON.parse(await read("../vercel.json"));
  const setup = await read("content/docs/docs/setup.mdx");
  const packs = await read("../../../scripts/package.sh");
  const latest = "https://github.com/dcramer/meh/releases/latest/download/";
  for (const build of Object.keys(BUILDS)) {
    const { destination } = redirects.find(({ source }) => {
      const builds = source.match(/^\/download\/:build\((.*)\)$/)?.[1];
      return builds?.split("|").includes(build);
    });
    if (build.startsWith("linux")) {
      assert.equal(destination, "/docs/setup/#on-a-linux-desktop");
      assert.match(setup, /^## On a Linux desktop$[^#]*install \| sh -s -- --app$/m);
      continue;
    }
    const file = destination.replace(":build", build);
    assert.ok(file.startsWith(latest), file);
    const name = file.slice(latest.length);
    const made = [name, name.replace(/-(x64|arm64)\./, "-$chip.")];
    assert.ok(made.some((name) => packs.includes(`$to/${name}`)), `package.sh doesn't make ${name}`);
  }
});
