import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { parse } from "yaml";

const at = (path) => new URL(`../../../${path}`, import.meta.url);
const read = (path) => readFileSync(at(path), "utf8");
const text = read("DESIGN.md");
const design = parse(text.split("---\n")[1]);

test("the design's colours are the app's", () => {
  const [, dark, light] = read("crates/meh-app/src/look.rs").split(/const (?:DARK|LIGHT): Look = Look \{/);
  for (const [name, look] of Object.entries({ dark, light })) {
    const colours = Object.entries(design.colors[name]);
    assert.ok(colours.length > 10, name);
    const used = colours.map(([token]) => [token, `#${look.match(new RegExp(`\\b${token.replaceAll("-", "_")}: hex\\(0x([0-9a-f]{6})\\)`))?.[1]}`]);
    assert.deepEqual(colours, used, name);
  }
});

test("the iPhone app's colours are the app's", () => {
  const camel = (name) => name.replace(/_(\w)/g, (_, letter) => letter.toUpperCase());
  const swift = read("ios/Meh/Look.swift");
  for (const name of ["DARK", "LIGHT"]) {
    const rust = read("crates/meh-app/src/look.rs").split(`const ${name}: Look = Look {`)[1].split("};")[0];
    const own = swift.split(`static let ${name.toLowerCase()} = Look(`)[1].split("\n    )")[0];
    const wanted = [...rust.matchAll(/(\w+): hex\(0x([0-9a-f]{6})\)/g)].map(([, token, hex]) => [camel(token), hex]);
    const found = [...own.matchAll(/(\w+): Color\(hex: 0x([0-9a-f]{6})\)/g)].map(([, token, hex]) => [token, hex]);
    assert.ok(wanted.length > 20, name);
    assert.deepEqual(found, wanted, name);
  }
});

test("the iPhone app's type is the design's", () => {
  const swift = read("ios/Meh/Type.swift");
  const size = (name) => Number(swift.match(new RegExp(`static let ${name}: CGFloat = (\\d+)`))[1]);
  for (const name of ["title", "body", "control", "note"]) assert.equal(`${size(name)}px`, design.typography[name].fontSize, name);
  const fonts = [...read("crates/meh-app/src/look.rs").matchAll(/fonts\/([\w-]+\.ttf)/g)].map(([, file]) => file);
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

test("the site greets people as the app does", () => {
  const page = read("web/site/src/pages/index.astro");
  const app = [...read("crates/meh-client/src/pleasantries.rs").matchAll(/\(Self::NewThread, (?:(\d+)\.\.=(\d+)|_)\) => &\["Good (\w+)\."\]/g)];
  const hours = app.map(([, from, to, name]) => (from ? `hour >= ${from} && hour <= ${to} ? "${name}"` : `"${name}"`));
  assert.equal(hours.length, 3);
  assert.ok(page.includes(`dataset.greeting = ${hours.join(" : ")};`));
  for (const [, , , name] of app) assert.ok(page.includes(`<span class="${name}">${name}.</span>`), name);
});
