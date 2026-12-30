import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const INSTALL = fileURLToPath(new URL("install-built.sh", import.meta.url));
const CHIP = process.arch === "arm64" ? "arm64" : "x64";
const linux = { skip: process.platform !== "linux" && "it's for Linux" };

let folder, home, programs;

const writeProgram = (at, does) => writeFile(at, `#!/bin/sh\n${does}\n`, { mode: 0o755 });

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-install-built-"));
  home = join(folder, "a home");
  programs = join(folder, "programs");
  await Promise.all([home, programs].map((at) => mkdir(at)));
});

afterEach(() => rm(folder, { recursive: true }));

const install = (...asked) =>
  new Promise((done) => {
    const env = { PATH: `${programs}:${process.env.PATH}`, HOME: home, TMPDIR: folder, MEH_RELEASE_KEYS: "one two" };
    execFile("sh", [INSTALL, ...asked], { env }, (error, stdout, stderr) => done({ ok: !error, said: stdout + stderr }));
  });

test("the Linux app goes where people have it, and leaves nothing else", linux, async () => {
  await mkdir(join(folder, "meh"));
  await writeProgram(join(folder, "meh/meh-app"), "echo built here");
  const archive = join(folder, `meh-linux-${CHIP}.tar.gz`);
  execFileSync("tar", ["-czf", archive, "-C", folder, "meh"]);
  const before = await readdir(folder);
  const { ok, said } = await install(archive);
  assert.ok(ok, said);
  assert.doesNotMatch(said, /download/);
  assert.equal(execFileSync(join(home, ".local/lib/meh/meh-app"), { encoding: "utf8" }), "built here\n");
  assert.ok((await readdir(join(home, ".local/share/applications"))).includes("meh.desktop"));
  assert.deepEqual(await readdir(folder), before);
});

test("an app that's open isn't replaced, since it would keep running the old one", async () => {
  const applications = join(folder, "Applications");
  const mac = join(folder, "meh-mac-arm64.dmg");
  const archive = join(folder, `meh-linux-${CHIP}.tar.gz`);
  await Promise.all([mac, archive].map((at) => writeFile(at, "")));
  for (const [open, ...asked] of [
    [join(applications, "meh.app/Contents/MacOS/meh-app"), mac, applications],
    [join(home, ".local/lib/meh/meh-app"), archive],
  ]) {
    for (const running of [open, `${open} meh://thread`]) {
      await writeProgram(join(programs, "ps"), `printf '%s\\n' /sbin/launchd '${running}' other`);
      const { ok, said } = await install(...asked);
      assert.ok(!ok);
      assert.match(said, /^meh is open, .*Quit it, .*run this again/);
    }
  }
});

const onAMac = async (ditto) => {
  await writeProgram(join(programs, "hdiutil"), `echo "$1" >> "${folder}/asked"`);
  await writeProgram(join(programs, "ditto"), ditto);
  await writeProgram(join(programs, "ps"), "echo /elsewhere/meh.app/Contents/MacOS/meh-app");
  const disk = join(folder, "meh-mac-arm64.dmg");
  await writeFile(disk, "");
  const applications = join(folder, "Applications");
  await mkdir(join(applications, "meh.app"), { recursive: true });
  await writeFile(join(applications, "meh.app/old"), "");
  const { ok, said } = await install(disk, applications);
  const asked = await readFile(join(folder, "asked"), "utf8");
  assert.equal(asked, "attach\ndetach\n");
  return { ok, said, applications };
};

test("the Mac app takes the old one's place", async () => {
  const { ok, said, applications } = await onAMac('mkdir "$2" && touch "$2/new"');
  assert.ok(ok, said);
  assert.deepEqual(await readdir(applications), ["meh.app"]);
  assert.deepEqual(await readdir(join(applications, "meh.app")), ["new"]);
});

test("a Mac app that can't be copied leaves the old one", async () => {
  const { ok, applications } = await onAMac("exit 1");
  assert.ok(!ok);
  assert.deepEqual(await readdir(join(applications, "meh.app")), ["old"]);
});

const onWindows = async (setup) => {
  const system32 = join(folder, "System32");
  const shell = join(system32, "WindowsPowerShell/v1.0");
  await mkdir(shell, { recursive: true });
  await writeProgram(join(shell, "powershell.exe"), "printf 'local\\r\\n'");
  await writeProgram(join(programs, "wslpath"), `[ "$1" = local ] && echo "${folder}/local" || echo "${system32}"`);
  const installer = join(folder, "meh-windows-x64.exe");
  await writeProgram(installer, setup);
  const done = await install(installer);
  assert.deepEqual(await readdir(join(folder, "local/meh-dev")), []);
  return done;
};

test("the Windows installer runs from Windows' own disk, without questions", async () => {
  const { ok, said } = await onWindows('echo "asked: $* in $(basename "$PWD")"');
  assert.ok(ok, said);
  assert.match(said, /^asked: \/S in meh-dev$/m);
  assert.match(said, /Open meh from the Start menu/);
});

test("a Windows app that stays open is said to be in the way", async () => {
  const { ok, said } = await onWindows("exit 2");
  assert.ok(!ok);
  assert.match(said, /still open on Windows, quit it/);
  assert.doesNotMatch(said, /Start menu/);
});

const KIND = `mehd-${process.platform}-${CHIP}`;
const ASKED = 'echo "asked: $*"';
const START = '[ "$1" = start ] && echo "started $(readlink "$0")" >&2 && exit';

const installMehd = async (does) => {
  const set = join(folder, "set");
  await mkdir(set, { recursive: true });
  await writeFile(join(set, "release.txt"), "");
  await writeProgram(join(set, KIND), `${ASKED}\n${does}`);
  const done = await install(set);
  return { ...done, said: done.said.replaceAll(set, "SET") };
};

const has = async (role, { runs } = {}) => {
  await mkdir(join(home, ".meh/run"), { recursive: true });
  await mkdir(join(home, ".local/bin"), { recursive: true });
  await writeFile(join(home, ".meh/meh.json"), JSON.stringify({ role: { role } }, null, 2));
  await writeFile(join(home, ".meh/run/mehd.pid"), "123");
  await writeProgram(join(programs, "ps"), `[ "$2" = 123 ] && echo ${runs ?? "something-else"}`);
  await writeFile(join(home, ".local/bin/mehd"), "the old one");
};
const inPlace = () => readFile(join(home, ".local/bin/mehd"), "utf8");

test("mehd goes to all devices through the gateway, and nothing is replaced by hand", async () => {
  for (const [role, runs] of [["gateway", "/Users/dana/.local/bin/mehd"], ["gateway", "mehd"], ["worker", undefined]]) {
    await has(role, { runs });
    const { ok, said } = await installMehd("exit 0");
    assert.ok(ok, said);
    assert.match(said, /^asked: update --from SET$/m);
    assert.doesNotMatch(said, /asked: start/);
    assert.equal(await inPlace(), "the old one");
  }
  const refused = await installMehd("echo 'error: it needs newer commits' >&2; exit 1");
  assert.ok(!refused.ok);
  assert.match(refused.said, /needs newer commits\nso not every device has the new mehd/);
  assert.equal(await inPlace(), "the old one");
});

test("a computer without meh gets it and hears how to set it up", async () => {
  const started = await installMehd(`[ "$1" != update ] || exit 8\n${START}`);
  assert.ok(started.ok, started.said);
  assert.deepEqual((await readdir(join(home, ".local/bin"))).sort(), ["meh", "mehd"]);
  const fresh = await installMehd("echo 'nothing here yet' >&2; exit 8");
  assert.ok(fresh.ok, fresh.said);
  assert.match(fresh.said, /meh setup gateway/);
  const taken = await installMehd("[ $1 != update ] || exit 8\necho 'port 7433 is taken' >&2; exit 1");
  assert.ok(!taken.ok);
  assert.match(taken.said, /port 7433 is taken/);
});

test("a gateway that's stopped gets it by hand, then every device, and keeps the old one if it doesn't start", async () => {
  await has("gateway");
  const broken = await installMehd("echo 'it crashed' >&2; exit 7");
  assert.ok(!broken.ok);
  assert.match(broken.said, /it crashed\nThe mehd you had is back/);
  assert.doesNotMatch(broken.said, /update --from/);
  assert.equal(await inPlace(), "the old one");
  const { ok, said } = await installMehd("exit 0");
  assert.ok(ok, said);
  assert.match(said, /^asked: update --from SET$/m);
  assert.match(await inPlace(), /asked/);
  assert.deepEqual((await readdir(join(home, ".local/bin"))).sort(), ["meh", "mehd"]);
});

test("one that was deleted while it runs is put back, so the update can replace it", async () => {
  const running = join(folder, "a cache/debug/mehd");
  await has("worker");
  await writeProgram(join(programs, "readlink"), "exit 1");
  await writeProgram(join(programs, "ps"), `echo '${running}'`);
  const { ok, said } = await installMehd(`[ -x '${running}' ]`);
  assert.ok(ok, said);
  assert.match(said, /^asked: update --from SET$/m);
  assert.doesNotMatch(said, /asked: start/);
  assert.deepEqual(await readdir(join(folder, "a cache/debug")), ["mehd"]);
  assert.equal(await inPlace(), "the old one");
});

test("anything else isn't installed", async () => {
  const other = join(folder, "notes.txt");
  await writeFile(other, "");
  const { ok, said } = await install(other);
  assert.ok(!ok);
  assert.match(said, /isn't a package of the app or a folder with mehd/);
});
