import assert from "node:assert/strict";
import { execFile, execFileSync, spawnSync } from "node:child_process";
import { appendFile, chmod, mkdir, mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";
import { isAsListed, sumsIn } from "./verify/record.mjs";

const SCRIPTS = fileURLToPath(new URL(".", import.meta.url));
const CHIP = process.arch === "arm64" ? "arm64" : "x64";
const SYSTEM = process.platform === "darwin" ? "darwin" : "linux";
const MEHD = `mehd-${SYSTEM}-${CHIP}`;
const APP = `meh-linux-${CHIP}.tar.gz`;
const linux = { skip: SYSTEM !== "linux" && "the app's archive is for Linux" };

let folder, release, home, server, key;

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
  const [, version] = (await readFile(join(release, "notice"), "utf8")).match(/^version (.*)$/m);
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
  key = join(own, "key.pem");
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

test("a mehd that can't run here leaves the one that can", async () => {
  await has("0.0.1");
  const built = join(release, "../built");
  await writeProgram(join(built, MEHD), 'echo "meh now needs a newer one" >&2; exit 1');
  await rm(release, { recursive: true });
  execFileSync(join(SCRIPTS, "release.sh"), [key, release, ...[MEHD, APP].map((name) => join(built, name))]);
  const { ok, said } = await install("--gateway");
  assert.ok(!ok, said);
  assert.match(said, /mehd doesn't run here: meh now needs a newer one/);
  assert.deepEqual(await readdir(join(home, ".local/bin")), ["mehd"]);
  assert.match(await readFile(join(home, ".local/bin/mehd"), "utf8"), /mehd 0\.0\.1/);
});

const has = async (version) => {
  const bin = join(home, ".local/bin");
  await mkdir(bin, { recursive: true });
  await writeProgram(join(bin, "mehd"), `echo "mehd ${version}"`);
};

test("a newer mehd stays", async () => {
  const offered = (await signed()).split("/").at(-1);
  await has("99.0.0-dev.2+abc");
  const { ok, said } = await install("--gateway");
  assert.ok(ok, said);
  assert.match(said, /mehd 99\.0\.0-dev\.2\+abc is already here and newer, so it stays/);

  await has(`${offered}-dev.2`);
  assert.match((await install("--gateway")).said, /mehd was asked: setup gateway/);
});

test("a device that gets a release only takes releases from then on", async () => {
  await mkdir(join(home, ".meh"));
  const own = join(home, ".meh/takes-own-builds");
  await writeFile(own, "");
  await has("99.0.0");
  await install("--gateway");
  assert.ok(await stat(own), "its newer build stayed");
  await has("0.0.1");
  assert.ok((await install("--gateway")).ok);
  await assert.rejects(stat(own), { code: "ENOENT" });
});

test("a release lists the sum and size of each file", async () => {
  const [, build, commit, isFor, itsKey, ...listed] = (await readFile(join(await signed(), "release.txt"), "utf8")).trim().split("\n");
  assert.match([build, commit, isFor, itsKey].join("\n"), /^build \d+\ncommit [0-9a-f]{40}\nfor production\nkey \S+$/);
  const { size } = await stat(join(await signed(), MEHD));
  assert.match(listed[0], new RegExp(`^[0-9a-f]{64}  ${MEHD}  ${size}$`));
  const release = await signed();
  isAsListed(release, sumsIn(release));
  assert.throws(() => isAsListed(release, { ...sumsIn(release), [MEHD]: "another" }), new RegExp(`lists another ${MEHD}, so`));
});

test("why mehd doesn't start is said", async () => {
  await has("99.0.0");
  const mehd = join(home, ".local/bin/mehd");
  const answers = (why, code = 1) => writeProgram(mehd, `[ "$1" = --version ] && echo "mehd 99.0.0" && exit\necho "${why}" >&2; exit ${code}`);
  await answers("mehd didn't start: port 7433 is taken");
  const failed = await install();
  assert.ok(!failed.ok);
  assert.match(failed.said, /port 7433 is taken/);

  await answers("nothing here yet", 8);
  const fresh = await install();
  assert.ok(fresh.ok, fresh.said);
  assert.match(fresh.said, /Next, run: meh setup gateway/);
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
    [both, join(folder, "lost.pem"), /no private key in .*lost\.pem/],
  ]) {
    const { ok, said } = check(keys, key);
    assert.ok(!ok, keys);
    assert.match(said, why);
  }
});

test("a key that isn't there has no public half, not a blank one", () => {
  const { status, stdout, stderr } = spawnSync(join(SCRIPTS, "release.sh"), ["--public", join(folder, "lost.pem")], { encoding: "utf8" });
  assert.deepEqual([status, stdout], [1, ""]);
  assert.match(stderr, /no private key in .*lost\.pem/);
});

test("a release says what's built in, or that nothing is", () => {
  const builtIn = (...asked) => spawnSync(join(SCRIPTS, "release.sh"), ["--built-in", ...asked], { encoding: "utf8" });
  const dsn = "https://abc@o1.ingest.us.sentry.io/2";
  const app = `Ov23.one ${"0a".repeat(20)}`;
  const sentry = "a1b2c3";
  for (const right of [[dsn, app, sentry], ["none", "none", "none"], [dsn, "none", sentry]]) {
    const { status, stderr } = builtIn(...right);
    assert.deepEqual([status, stderr], [0, ""]);
  }
  for (const wrong of ["", " ", "o1.ingest.us.sentry.io/2", "https://o1.ingest.us.sentry.io/2", "https://abc@o1.ingest.us.sentry.io", `${dsn}\nnone`]) {
    const { status, stderr } = builtIn(wrong, app, sentry);
    assert.equal(status, 1, wrong);
    assert.match(stderr, /MEH_SENTRY_DSN has to be/);
  }
  for (const wrong of ["", "Ov23.one", `Ov23.one ${"0a".repeat(19)}`, `${app} more`, `${app}\nnone`]) {
    const { status, stderr } = builtIn(dsn, wrong, sentry);
    assert.equal(status, 1, wrong);
    assert.match(stderr, /MEH_GITHUB_APP has to be/);
  }
  for (const wrong of ["", " ", `${sentry} its-secret`, `${sentry}\nnone`]) {
    const { status, stderr } = builtIn(dsn, app, wrong);
    assert.equal(status, 1, wrong);
    assert.match(stderr, /MEH_SENTRY_APP has to be/);
  }
});

const giveNotice = async (says, version = "", by = key) => {
  const from = join(await mkdtemp(join(folder, "notice-")), "notice.txt");
  await writeFile(from, says);
  const { status, stderr } = spawnSync(
    join(SCRIPTS, "release.sh"),
    ["--notice", by, join(release, "notice"), from, ...(version ? [version] : [])],
    { encoding: "utf8", env: { ...process.env, MEH_BUILD: "7" } },
  );
  return { ok: status === 0, said: stderr };
};

test("a release that's withdrawn isn't installed any more", async () => {
  await rename(await signed(), join(release, "0.0.1"));
  assert.ok((await giveNotice("version 0.0.1\n")).ok);
  const { said } = await install();
  assert.match(said, /downloading mehd 0\.0\.1 /);
});

test("the version on offer isn't believed from anyone else", async () => {
  const notice = join(release, "notice");
  const right = await readFile(notice, "utf8");
  await writeFile(notice, right.replace(/^version .*$/m, "version 0.0.1"));
  const changed = await install();
  const { key: another } = await makeKey("another");
  assert.ok((await giveNotice("version latest\n", "0.0.1", another)).ok);
  const signedByAnother = await install();
  for (const { ok, said } of [changed, signedByAnother]) {
    assert.ok(!ok);
    assert.match(said, /couldn't tell which version is on offer, so nothing was installed/);
  }
  assert.deepEqual(await readdir(home), []);
});

test("a notice that meh wouldn't understand isn't signed", async () => {
  const everything = [
    "version 0.2.0",
    "agent claude_code 2.1.300",
    "agent codex 0.200.3",
    "agent antigravity 1.5.40",
    "reports https://abc@o1.ingest.sentry.io/2",
    "nightly none",
  ];
  assert.deepEqual(await giveNotice(`${everything.join("\n")}\n`), { ok: true, said: "" });
  assert.ok((await giveNotice("version 0.2.0\nreports none\n")).ok);
  const wrong = ["agent claude 2.1.300", "agent codex", "reports http://abc@example.com/2", "run something"];
  for (const says of [...wrong.map((line) => `version 0.2.0\n${line}\n`), "", "version latest\n", "version soon\n", "version 0.2.0\nversoin 0.3.0\n"]) {
    const before = await readFile(join(release, "notice"), "utf8");
    const { ok, said } = await giveNotice(says);
    assert.ok(!ok, says);
    assert.match(said, /which version is on offer|wouldn't understand/);
    assert.equal(await readFile(join(release, "notice"), "utf8"), before);
  }
});

test("a changed list isn't believed", async () => {
  await appendFile(join(await signed(), "release.txt"), "changed\n");
  const { ok, said } = await install();
  assert.ok(!ok);
  assert.match(said, /the signature is wrong, so nothing was installed/);
  assert.deepEqual(await readdir(home), []);
});
