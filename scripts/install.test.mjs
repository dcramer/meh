import assert from "node:assert/strict";
import { execFile, execFileSync, spawnSync } from "node:child_process";
import { appendFile, chmod, mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const SCRIPTS = fileURLToPath(new URL(".", import.meta.url));
const CHIP = process.arch === "arm64" ? "arm64" : "x64";
const SYSTEM = process.platform === "darwin" ? "darwin" : "linux";
const MEHD = `mehd-${SYSTEM}-${CHIP}`;
const APP = `meh-linux-${CHIP}.tar.gz`;
const linux = { skip: SYSTEM !== "linux" && "the app's archive is for Linux" };

let folder, release, home, server;

const writeProgram = async (at, does) => {
  await writeFile(at, `#!/bin/sh\n${does}\n`);
  await chmod(at, 0o755);
};

const install = (...asked) =>
  new Promise((done) => {
    const env = {
      PATH: process.env.PATH,
      HOME: home,
      MEH_RELEASES: `http://127.0.0.1:${server.address().port}`,
    };
    execFile("sh", [join(release, "install"), ...asked], { env }, (error, stdout, stderr) =>
      done({ ok: !error, said: stdout + stderr }),
    );
  });

const signed = async () => {
  const [version] = (await readFile(join(release, "latest"), "utf8")).split("\n");
  return join(release, version);
};

before(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-install-"));
  server = createServer(async (request, response) => {
    const found = await readFile(join(release, request.url)).catch(() => null);
    response.writeHead(found ? 200 : 404).end(found);
  });
  await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
});

after(async () => {
  server.close();
  await rm(folder, { recursive: true });
});

beforeEach(async () => {
  const own = await mkdtemp(join(folder, "test-"));
  const built = join(own, "built");
  home = join(own, "a home");
  release = join(own, "release");
  await Promise.all([home, join(own, "meh"), built].map((at) => mkdir(at)));
  await writeProgram(join(built, MEHD), 'echo "mehd was asked: $*"');
  await writeProgram(join(own, "meh/meh-app"), "echo the app");
  await writeFile(join(own, "meh/meh.png"), "a moon");
  execFileSync("tar", ["-czf", join(built, APP), "-C", own, "meh"]);
  const key = join(own, "key.pem");
  execFileSync("openssl", ["ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", key]);
  const programs = [MEHD, APP].map((name) => join(built, name));
  execFileSync(join(SCRIPTS, "release.sh"), [key, release, ...programs]);
});

test("mehd is installed, then set up", async () => {
  const { ok, said } = await install("--gateway", "--code", "K7Q4M2");
  assert.ok(ok, said);
  assert.match(said, /mehd was asked: setup gateway --code K7Q4M2/);
  assert.deepEqual(await readdir(join(home, ".local/bin")), ["meh", "mehd"]);
});

test("the app gets a folder and a place in the menu", linux, async () => {
  const { ok, said } = await install("--app");
  assert.ok(ok, said);
  const app = join(home, ".local/lib/meh");
  assert.equal(execFileSync(join(app, "meh-app"), { encoding: "utf8" }), "the app\n");
  const entry = await readFile(join(home, ".local/share/applications/meh.desktop"), "utf8");
  assert.ok(entry.includes(`\nExec="${app}/meh-app"\n`), entry);
  assert.ok(entry.includes(`\nIcon=${app}/meh.png\n`), entry);
  await assert.rejects(stat(join(home, ".local/bin")), "the app puts mehd there itself");
});

test("installing the app again replaces all of it", linux, async () => {
  await install("--app");
  await writeFile(join(home, ".local/lib/meh/left-over"), "");
  const { ok, said } = await install("--app");
  assert.ok(ok, said);
  assert.deepEqual(await readdir(join(home, ".local/lib")), ["meh"]);
  assert.deepEqual(await readdir(join(home, ".local/lib/meh")), ["meh-app", "meh.png"]);
});

for (const [name, file, asked] of [
  ["mehd", MEHD, []],
  ["app", APP, ["--app"]],
]) {
  test(`a changed ${name} isn't installed`, name === "app" ? linux : {}, async () => {
    await appendFile(join(await signed(), file), "changed");
    const { ok, said } = await install(...asked);
    assert.ok(!ok);
    assert.match(said, /the download is damaged, so nothing was installed/);
    assert.deepEqual(await readdir(home), []);
  });
}

const makeKey = async (name) => {
  const key = join(await mkdtemp(join(folder, "key-")), `${name}.pem`);
  execFileSync("openssl", ["ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", key]);
  return { key, open: execFileSync(join(SCRIPTS, "release.sh"), ["--public", key], { encoding: "utf8" }) };
};

const check = (...asked) => {
  const { status, stderr } = spawnSync(join(SCRIPTS, "release.sh"), ["--check", ...asked], { encoding: "utf8" });
  return { ok: status === 0, said: stderr };
};

test("a release needs two real keys, and one of them signs it", async () => {
  const [first, spare, another] = await Promise.all(["first", "spare", "another"].map(makeKey));
  const both = `${first.open} ${spare.open}`;
  assert.deepEqual(check(both), { ok: true, said: "" });
  assert.deepEqual(check(`${first.open}\n${spare.open}\n`, spare.key), { ok: true, said: "" });
  assert.deepEqual(check(both, first.key), { ok: true, said: "" });
  for (const [keys, key, why] of [
    ["", "", /needs two different keys/],
    [first.open, "", /needs two different keys/],
    [`${first.open} ${first.open}`, "", /needs two different keys/],
    [`${first.open} ${spare.open.slice(0, -9)}`, "", /isn't a public key/],
    [both, another.key, /belongs to none of these/],
  ]) {
    const { ok, said } = check(keys, key);
    assert.ok(!ok, keys);
    assert.match(said, why);
  }
});

test("a changed list isn't believed", async () => {
  await appendFile(join(await signed(), "release.txt"), "changed\n");
  const { ok, said } = await install();
  assert.ok(!ok);
  assert.match(said, /the signature is wrong, so nothing was installed/);
  assert.deepEqual(await readdir(home), []);
});
