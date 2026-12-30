import { existsSync, readdirSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";

const OUT = ".vercel/output";
const read = (file: string) => JSON.parse(readFileSync(`${OUT}/${file}`, "utf8"));

it("gives Vercel one function for every address that isn't a file, and the files with their headers", () => {
  const { routes, crons } = read("config.json");
  const [files, filesystem, rest] = routes;
  const isFile = new RegExp(`^${files.src}$`);
  const names = readdirSync("public").filter((name) => name !== "_headers");
  expect(names.filter((name) => !isFile.test(`/${name}`) || !existsSync(`${OUT}/static/${name}`))).toEqual([]);
  expect(existsSync(`${OUT}/static/_headers`)).toBe(false);
  expect(isFile.test("/acme/rocket.js")).toBe(false);
  expect(files.headers).toMatchObject({ "X-Content-Type-Options": "nosniff" });
  expect([filesystem, rest]).toEqual([{ handle: "filesystem" }, { src: "/.*", dest: "/index" }]);
  expect(crons).toEqual([{ path: "/cleanup", schedule: "0 4 * * *" }]);
});

it("lets a function run longer than an agent may wait for an answer", () => {
  const { runtime, handler, maxDuration } = read("functions/index.func/.vc-config.json");
  expect(runtime).toBe(`nodejs${readFileSync("../.node-version", "utf8").split(".")[0]}.x`);
  expect(existsSync(`${OUT}/functions/index.func/${handler}`)).toBe(true);
  const [, wait] = /WAIT_MS = ([\d_]+)/.exec(readFileSync("src/tools.ts", "utf8"))!;
  expect(maxDuration * 1000).toBeGreaterThan(Number(wait!.replaceAll("_", "")) + 20_000);
});
