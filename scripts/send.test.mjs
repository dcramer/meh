import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { chmod, mkdir, mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const SEND = fileURLToPath(new URL("send.sh", import.meta.url));

const SSH = `
while [ $# -gt 0 ]; do
  case "$1" in
    -fN | -O) exit ;;
    --) shift 2; break ;;
    -o) shift 2 ;;
    *) shift ;;
  esac
done
export HOME="$THERE" SHELL=/bin/bash
exec sh -c "$1"`;

const UNAME = `
case "$1" in
  -s) echo Linux ;;
  *) echo "\${KIND:-Linux x86_64}" ;;
esac`;

const MEHD = `#!/bin/sh
case "$1" in
  --version) echo "mehd new" ;;
  start) echo "$START" >&2; [ "$START" = started ] ;;
  *) for word in "$@"; do echo "asked: $word"; done ;;
esac`;

let folder, there;

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-send-"));
  there = join(folder, "a home");
  const programs = join(folder, "programs");
  const built = join(folder, "target/x86_64-unknown-linux-musl/release");
  await Promise.all([there, programs, built].map((at) => mkdir(at, { recursive: true })));
  await writeFile(join(built, "mehd"), MEHD);
  const pretend = {
    ssh: SSH,
    uname: UNAME,
    id: 'echo "${ID:-1000}"',
    rustup: "echo x86_64-unknown-linux-musl",
    cargo: `[ "$1" != metadata ] || echo '{"target_directory":"${folder}/target"}'`,
    strip: 'cp "$4" "$3"',
  };
  for (const [name, does] of Object.entries(pretend)) {
    await writeFile(join(programs, name), `#!/bin/sh\n${does}\n`);
    await chmod(join(programs, name), 0o755);
  }
});

afterEach(() => rm(folder, { recursive: true }));

const send = (asked, more = {}) =>
  new Promise((done) => {
    const env = {
      PATH: `${join(folder, "programs")}:${process.env.PATH}`,
      THERE: there,
      CARGO_TARGET_DIR: join(folder, "target"),
      MEH_VERSION: "0.1.0-dev.1",
      START: "started",
      ...more,
    };
    const child = execFile("sh", [SEND, ...asked], { env }, (error, stdout, stderr) => done({ ok: !error, said: stdout + stderr }));
    child.stdin.end();
  });

test("a device that has meh gets the new one and starts it", async () => {
  await mkdir(join(there, ".local/bin"), { recursive: true });
  await writeFile(join(there, ".local/bin/mehd"), "the old one");
  const { ok, said } = await send(["atlas"]);
  assert.ok(ok, said);
  assert.match(said, /^started$/m);
  assert.match(said, /^If it's a gateway, .*: ssh atlas \.local\/bin\/meh setup code$/m);
  assert.doesNotMatch(said, /asked/);
  assert.deepEqual(await readdir(join(there, ".local/bin")), ["meh", "mehd"]);
  assert.equal(await readFile(join(there, ".local/bin/meh"), "utf8"), MEHD);
});

test("a new device becomes a gateway", async () => {
  const { ok, said } = await send(["atlas"], { START: "meh: this device isn't set up" });
  assert.ok(ok, said);
  assert.match(said, /asked: setup\nasked: gateway/);
});

test("a device that can't start says why, and isn't set up again", async () => {
  const { ok, said } = await send(["atlas"], { START: "couldn't start mehd" });
  assert.ok(!ok, said);
  assert.match(said, /couldn't start mehd/);
  assert.doesNotMatch(said, /asked/);
});

test("what follows the device is asked of meh there, word for word", async () => {
  const { ok, said } = await send(["atlas", "thread", "start", "Don't break $HOME"]);
  assert.ok(ok, said);
  assert.match(said, /asked: thread\nasked: start\nasked: Don't break \$HOME\n/);
});

for (const [what, asked, more, why] of [
  ["root", ["atlas"], { ID: "0" }, /not root/],
  ["a processor this computer can't build for", ["atlas"], { KIND: "Linux riscv64" }, /no mehd for Linux riscv64/],
  ["an option in place of a device", ["-oProxyCommand=x"], {}, /say which device/],
]) {
  test(`${what} is refused before anything is copied`, async () => {
    const { ok, said } = await send(asked, more);
    assert.ok(!ok, said);
    assert.match(said, why);
    assert.deepEqual(await readdir(there), []);
  });
}
