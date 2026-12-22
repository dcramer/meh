import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmod, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const GIVE = fileURLToPath(new URL("give.sh", import.meta.url));
const CHIP = process.arch === "arm64" ? "arm64" : "x64";
let folder;

const writes = async (at, text, mode = 0o644) => {
  const path = join(folder, at);
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, text);
  await chmod(path, mode);
};
const program = (at, does) => writes(at, `#!/bin/sh\n${does}\n`, 0o755);

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-give-"));
  await program(`set/mehd-${process.platform}-${CHIP}`, 'echo "$(basename "$0") $* through ${MEH_APP_HOME:-its own}"');
});

afterEach(() => rm(folder, { recursive: true }));

const gives = (...asked) => speaks(...asked, join(folder, "set"));
const speaks = (...asked) => {
  const env = { PATH: `${join(folder, "programs")}:${process.env.PATH}`, HOME: join(folder, "home"), TMPDIR: folder };
  const { status, stdout, stderr } = spawnSync("sh", [GIVE, ...asked], { env, encoding: "utf8" });
  assert.equal(status, 0, stderr);
  return stdout.replaceAll(folder, "").trim();
};

const isInWsl = async ({ role, isPaired }) => {
  await program("system32/WindowsPowerShell/v1.0/powershell.exe", "printf 'windows\\r\\n'");
  await program("programs/wslpath", `[ "$1" = windows ] && echo "${folder}/windows" || echo "${folder}/system32"`);
  await writes("home/.meh/meh.json", JSON.stringify({ role: { role } }, null, 2));
  await writes("windows/.meh/app/app.json", JSON.stringify(isPaired ? { paired: { device: 1 } } : {}, null, 2));
};

test("the new mehd gives its set by itself, or only asks what the gateway runs", async () => {
  assert.equal(gives(), "meh update --from /set through its own");
  assert.equal(gives("--runs"), "mehd gateway-runs through its own");
  await program("home/.local/bin/mehd", 'echo "the installed one: $*"');
  assert.equal(speaks("--runs"), "the installed one: gateway-runs");
});

test("in WSL it goes through the Windows app only if that one's paired, and WSL isn't the gateway", async () => {
  for (const [role, isPaired, through] of [
    ["worker", true, "/windows/.meh/app"],
    ["worker", false, "its own"],
    ["gateway", true, "its own"],
  ]) {
    await isInWsl({ role, isPaired });
    assert.equal(gives(), `meh update --from /set through ${through}`, `${role} ${isPaired}`);
  }
});
