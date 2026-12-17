import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { icons, sharing } from "./head.js";

const OPAQUE = 2;
const site = (path) => new URL(`../public${path}`, import.meta.url);
const brand = (path) => new URL(`../../../brand/${path}`, import.meta.url);

function picture(file) {
  const png = readFileSync(file);
  return { width: png.readUInt32BE(16), height: png.readUInt32BE(20), isOpaque: png[25] === OPAQUE };
}

test("every icon a page names is there", () => {
  assert.deepEqual(icons.map(({ attrs }) => attrs.href).filter((path) => !existsSync(site(path))), []);
});

test("the manifest's icons have the sizes it says", () => {
  for (const { src, sizes, purpose } of JSON.parse(readFileSync(site("/site.webmanifest"), "utf8")).icons) {
    const { width, height, isOpaque } = picture(site(src));
    assert.equal(`${width}x${height}`, sizes, src);
    assert.equal(isOpaque, purpose === "maskable", src);
  }
});

test("the shared picture has the size the pages say", () => {
  const said = Object.fromEntries(sharing.map(({ attrs }) => [attrs.property, attrs.content]));
  const { pathname } = new URL(said["og:image"]);
  assert.deepEqual(picture(site(pathname)), { width: +said["og:image:width"], height: +said["og:image:height"], isOpaque: true });
});

test("the phone and store icons are what Apple and Google take", () => {
  assert.deepEqual(picture(site("/apple-touch-icon.png")), { width: 180, height: 180, isOpaque: true });
  assert.deepEqual(picture(brand("ios/icon.png")), { width: 1024, height: 1024, isOpaque: true });
  assert.deepEqual(picture(brand("ios/icon-dark.png")), { width: 1024, height: 1024, isOpaque: false });
  assert.deepEqual(picture(brand("ios/icon-tinted.png")), { width: 1024, height: 1024, isOpaque: false });
  assert.deepEqual(picture(brand("android/foreground.png")), { width: 432, height: 432, isOpaque: false });
  assert.deepEqual(picture(brand("android/play-feature.png")), { width: 1024, height: 500, isOpaque: true });
});
