import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { parse } from "yaml";

const at = (path) => new URL(`../../../${path}`, import.meta.url);
const read = (path) => readFileSync(at(path), "utf8");
const text = read("DESIGN.md");
const design = parse(text.split("---\n")[1]);

test("the design's colours are the app's", () => {
  const looks = read("web/conversation/dev/looks.ts");
  for (const name of ["dark", "light"]) {
    const { colours: its } = JSON.parse(looks.match(new RegExp(`\\bmeh_${name}: (.*),\n`))[1]);
    const colours = Object.entries(design.colors[name]);
    assert.ok(colours.length > 10, name);
    assert.deepEqual(colours, colours.map(([token]) => [token, its[token.replaceAll("-", "_")]]), name);
  }
});

test("the iPhone app's type is the design's", () => {
  const swift = read("ios/Meh/Typography.swift");
  const size = (name) => Number(swift.match(new RegExp(`static let ${name}: CGFloat = (\\d+)`))[1]);
  for (const name of ["title", "body", "control", "note"]) assert.equal(`${size(name)}px`, design.typography[name].fontSize, name);
  const fonts = [...read("crates/meh-app/src/theme.rs").matchAll(/fonts\/([\w-]+\.ttf)/g)].map(([, file]) => file);
  const bundled = [...read("ios/project.yml").matchAll(/fonts\/([\w-]+\.ttf)/g)].map(([, file]) => file);
  const named = read("ios/project.yml").split("UIAppFonts:")[1].match(/- ([\w-]+\.ttf)/g).map((line) => line.slice(2));
  assert.equal(fonts.length, 6);
  assert.deepEqual(bundled, fonts);
  assert.deepEqual(named, fonts);
});

test("the design's night and day are the site's", () => {
  const [, light, dark] = read("web/site/src/docs.css").split(/--band: /);
  const { primary, secondary, "on-primary": onPrimary, "on-secondary": onSecondary } = design.colors;
  assert.ok(light.startsWith(secondary) && light.includes(`--on-band: ${onSecondary}`));
  assert.ok(dark.startsWith(primary) && dark.includes(`--on-band: ${onPrimary}`));
});

test("the design's motion is the app's", () => {
  const motion = read("crates/meh-app/src/motion.rs");
  const curve = motion.match(/const CURVE: \[f32; 4\] = \[(.*?)\]/)[1].split(",").map(Number).join(", ");
  for (const [name, { duration, timingFunction }] of Object.entries(design.motion)) {
    assert.equal(duration, `${motion.match(new RegExp(`${name.toUpperCase()}: Duration = Duration::from_millis\\((\\d+)\\)`))[1]}ms`, name);
    assert.equal(timingFunction, `cubic-bezier(${curve})`, name);
  }
});

test("the files the design names are there", () => {
  const brand = [...text.split("## Logo and icons")[1].matchAll(/`((?:ios\/|android\/)?[\w-]+\.(?:svg|png))`/g)].map(([, name]) => `brand/${name}`);
  const linked = [...text.matchAll(/\]\((?!https:)([^)#]+)\)/g)].map(([, path]) => path);
  assert.ok(brand.length > 12 && linked.length > 5);
  assert.deepEqual([...brand, ...linked].filter((path) => !existsSync(at(path))), []);
});

test("the site greets people as the app does, with the moon in the evening and the sun before it", () => {
  const page = read("web/site/src/pages/index.astro");
  const app = [...read("crates/meh-client/src/empty_states.rs").matchAll(/\(Self::NewThread, (?:(\d+)\.\.=(\d+)|_)\) => &\["Good (\w+)\."\]/g)];
  assert.equal(app.length, 3);
  for (const [, , , name] of app) assert.ok(page.includes(`<span class="${name}">${name}.</span>`), name);
  const script = read("web/site/src/Splash.astro").match(/<script is:inline>(.*?)<\/script>/s)[1];
  for (let hour = 0; hour < 24; hour++) {
    const dataset = {};
    const clock = class { getHours() { return hour; } };
    new Function("document", "Date", script)({ documentElement: { dataset }, querySelector: () => ({}) }, clock);
    const [, , , greeting] = app.find(([, from, to]) => !from || (hour >= from && hour <= to));
    assert.deepEqual(dataset, { greeting, time: greeting === "evening" ? "night" : "day" }, `at ${hour}`);
  }
});
