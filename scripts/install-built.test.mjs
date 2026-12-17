import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { chmod, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const INSTALL = fileURLToPath(new URL("install-built.sh", import.meta.url));
const CHIP = process.arch === "arm64" ? "arm64" : "x64";
const linux = { skip: process.platform !== "linux" && "it's for Linux" };

let folder, home, programs;

const writeProgram = async (at, does) => {
  await writeFile(at, `#!/bin/sh\n${does}\n`);
  await chmod(at, 0o755);
};

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-install-built-"));
  home = join(folder, "a home");
  programs = join(folder, "programs");
  await Promise.all([home, programs].map((at) => mkdir(at)));
});

afterEach(() => rm(folder, { recursive: true }));

const install = (...asked) =>
  new Promise((done) => {
    const env = { PATH: `${programs}:${process.env.PATH}`, HOME: home, TMPDIR: folder };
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
  assert.equal(execFileSync(join(home, ".local/lib/meh/meh-app"), { encoding: "utf8" }), "built here\n");
  assert.ok((await readdir(join(home, ".local/share/applications"))).includes("meh.desktop"));
  assert.deepEqual(await readdir(folder), before);
});

const onAMac = async (ditto) => {
  await writeProgram(join(programs, "hdiutil"), `echo "$1" >> "${folder}/asked"`);
  await writeProgram(join(programs, "ditto"), ditto);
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
  assert.match(said, /still open on Windows, close it/);
  assert.doesNotMatch(said, /Start menu/);
});

test("anything else isn't installed", async () => {
  const other = join(folder, "mehd-linux-x64");
  await writeFile(other, "");
  const { ok, said } = await install(other);
  assert.ok(!ok);
  assert.match(said, /isn't a package of the app/);
});
