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
  status) echo "it's running" ;;
  *)
    for word in "$@"; do echo "asked: $word"; done
    [ -z "$FAILS" ] || [ -e "$HOME/tried" ] || { touch "$HOME/tried"; echo "error: $FAILS" >&2; exit 1; } ;;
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
      ...more,
    };
    const child = execFile("sh", [SEND, ...asked], { env }, (error, stdout, stderr) => done({ ok: !error, said: stdout + stderr }));
    child.stdin.end();
  });

const has = async (role) => {
  await mkdir(join(there, ".meh"), { recursive: true });
  const config = { device: "x", name: "atlas", role: { role, paired: { device: "x" } } };
  await writeFile(join(there, ".meh/meh.json"), JSON.stringify(config, null, 2));
};

test("a worker gets the new one and stays a worker", async () => {
  await has("worker");
  await mkdir(join(there, ".local/bin"), { recursive: true });
  await writeFile(join(there, ".local/bin/mehd"), "the old one");
  const { ok, said } = await send(["atlas"]);
  assert.ok(ok, said);
  assert.match(said, /^asked: start\nit's running$/m);
  assert.doesNotMatch(said, /setup/);
  assert.deepEqual(await readdir(join(there, ".local/bin")), ["meh", "mehd"]);
  assert.equal(await readFile(join(there, ".local/bin/meh"), "utf8"), MEHD);
});

test("a new device and a gateway both end with a link", async () => {
  for (const before of [undefined, "gateway"]) {
    if (before) await has(before);
    const { ok, said } = await send(["atlas"]);
    assert.ok(ok, said);
    assert.match(said, /^asked: setup\nasked: gateway$/m);
  }
});

test("a start that timed out is tried once more, and nothing else is", async () => {
  const slow = await send(["atlas"], { FAILS: "couldn't start mehd: Connection timed out" });
  assert.ok(slow.ok, slow.said);
  assert.equal(slow.said.match(/asked: gateway/g).length, 2);
  await rm(join(there, "tried"));
  const taken = await send(["atlas"], { FAILS: "port 7433 is taken" });
  assert.ok(!taken.ok, taken.said);
  assert.equal(taken.said.match(/asked: gateway/g).length, 1);
});

test("--join uses a link from the gateway on this computer", async () => {
  const link = "https://10.0.0.2:7433/#K7Q4M2,10.0.0.3:7433";
  const own = join(folder, "programs/meh");
  await writeFile(own, `#!/bin/sh\n[ "$*" = "setup code" ] && printf '%s\\n\\nPaste it' '${link}'\n`);
  await chmod(own, 0o755);
  const joined = await send(["atlas", "--join"]);
  assert.ok(joined.ok, joined.said);
  assert.ok(joined.said.includes(`asked: setup\nasked: join\nasked: ${link}\n`), joined.said);

  await rm(there, { recursive: true });
  await mkdir(there);
  await writeFile(own, "#!/bin/sh\necho \"error: this device isn't a gateway\" >&2; exit 1\n");
  const none = await send(["atlas", "--join"]);
  assert.ok(!none.ok, none.said);
  assert.match(none.said, /isn't a gateway\n.*meh setup code/);
  assert.deepEqual(await readdir(there), []);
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
