import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { chmod, mkdir, mkdtemp, readFile, readdir, rm, truncate, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const SEND = fileURLToPath(new URL("send.sh", import.meta.url));

const TARGETS = [
  "x86_64-unknown-linux-musl",
  "aarch64-unknown-linux-musl",
  "x86_64-apple-darwin",
  "aarch64-apple-darwin",
];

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
  -s) echo "\${HERE:-Linux}" ;;
  -m) echo x86_64 ;;
  *) echo "\${KIND-Linux x86_64}" ;;
esac`;

const MEHD = `#!/bin/sh
case "$1" in
  --version) echo "mehd new" ;;
  status) echo "it's running" ;;
  steps) echo "$STEP" ;;
  *)
    for word in "$@"; do echo "asked: $word"; done
    [ -z "$FAILS" ] || [ -e "$HOME/tried" ] || { touch "$HOME/tried"; echo "error: $FAILS" >&2; exit "\${CODE:-1}"; } ;;
esac`;

let folder, there;

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-send-"));
  there = join(folder, "a home");
  const programs = join(folder, "programs");
  const built = TARGETS.map((target) => join(folder, "target", target, "release"));
  const tools = join(folder, "rust/bin");
  const libraries = join(folder, "rust/lib");
  await Promise.all([there, programs, tools, libraries, ...built].map((at) => mkdir(at, { recursive: true })));
  await Promise.all(built.map((at) => writeFile(join(at, "mehd"), MEHD)));
  await writeFile(join(tools, "rust-objcopy"), '#!/bin/sh\ncp "$2" "$3"\n', { mode: 0o755 });
  const pretend = {
    ssh: SSH,
    uname: UNAME,
    id: 'echo "${ID:-1000}"',
    rustup: `printf '%s\\n' ${TARGETS.join(" ")}`,
    gh: "exit 1",
    git: '[ "$1" = show ] && echo "threads 1 a step of main"',
    dsymutil: "exit 0",
    strip: "exit 0",
    otool: 'printf "%s:\\n\\t/usr/lib/libSystem.B.dylib\\n" "$2"',
    codesign:
      'case "$1" in\n  --verify) exit 0 ;;\n  --display) echo "Identifier=tools.meh.mehd" ;;\n  *) for program in "$@"; do :; done; printf "\\n# signed as %s\\n" "$3" >> "$program" ;;\nesac',
    rustc: `echo "${folder}/rust/lib"`,
    cargo: `[ "$1" = metadata ] && echo '{"target_directory":"${folder}/target"}' || echo "cargo $*"`,
    zig: "exit 0",
    "cargo-zigbuild": "exit 0",
    rcodesign: 'for program in "$@"; do :; done\nprintf "\\n# signed as %s\\n" "$3" >> "$program"',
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
      XDG_CACHE_HOME: join(folder, "cache"),
      MEH_VERSION: "0.1.0-dev.1",
      MEH_BUILD: "1",
      STEP: "threads 1 a step of main",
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
  assert.deepEqual(await readdir(join(there, ".meh")), ["meh.json"]);
  assert.equal(await readFile(join(there, ".local/bin/meh"), "utf8"), MEHD);
});

test("one with a database step that main doesn't have isn't put in place", async () => {
  await mkdir(join(there, ".local/bin"), { recursive: true });
  await writeFile(join(there, ".local/bin/mehd"), "the old one");
  const { ok, said } = await send(["atlas"], { STEP: "threads 2 a step of a branch" });
  assert.ok(!ok);
  assert.match(said, /changes the database in a way that main doesn't yet.*:\nthreads 2 a step of a branch\n/);
  assert.equal(await readFile(join(there, ".local/bin/mehd"), "utf8"), "the old one");
});

test("a device gets the kind it needs, whatever this computer is", async () => {
  for (const [here, kind, target, builder] of [
    ["Linux", "Linux x86_64", "x86_64-unknown-linux-musl", "zigbuild"],
    ["Linux", "Linux aarch64", "aarch64-unknown-linux-musl", "zigbuild"],
    ["Linux", "Darwin x86_64", "x86_64-apple-darwin", "zigbuild"],
    ["Linux", "Darwin arm64", "aarch64-apple-darwin", "zigbuild"],
    ["Darwin", "Linux x86_64", "x86_64-unknown-linux-musl", "zigbuild"],
    ["Darwin", "Linux aarch64", "aarch64-unknown-linux-musl", "zigbuild"],
    ["Darwin", "Darwin x86_64", "x86_64-apple-darwin", "build"],
    ["Darwin", "Darwin arm64", "aarch64-apple-darwin", "build"],
  ]) {
    const { ok, said } = await send(["atlas"], { HERE: here, KIND: kind });
    assert.ok(ok, said);
    assert.match(said, new RegExp(`^cargo ${builder} --locked --release -p mehd --target ${target}$`, "m"));
    const isSigned = (await readFile(join(there, ".local/bin/mehd"), "utf8")).endsWith("# signed as tools.meh.mehd\n");
    assert.equal(isSigned, kind.startsWith("Darwin"), kind);
  }
});

test("cross-building Linux mehd puts zig ar and ranlib on PATH for configure scripts", async () => {
  await writeFile(join(folder, "programs/zig"), '#!/bin/sh\necho "zig $*"\n', { mode: 0o755 });
  await writeFile(
    join(folder, "programs/cargo"),
    `#!/bin/sh
if [ "$1" = metadata ]; then
  echo '{"target_directory":"${folder}/target"}'
  exit 0
fi
x86_64-unknown-linux-musl-ar crus libtest.a foo.o
aarch64-unknown-linux-musl-ranlib libtest.a
printf 'x86_64_ldflags=%s\\naarch64_ldflags=%s\\n' "\${X86_64_UNKNOWN_LINUX_MUSL_LDFLAGS+set}" "\${AARCH64_UNKNOWN_LINUX_MUSL_LDFLAGS+set}"
`,
    { mode: 0o755 },
  );
  const { ok, said } = await send(["atlas"], { HERE: "Darwin", KIND: "Linux x86_64" });
  assert.ok(ok, said);
  assert.match(said, /^zig ar crus libtest\.a foo\.o$/m);
  assert.match(said, /^zig ranlib libtest\.a$/m);
  assert.match(said, /^x86_64_ldflags=set\naarch64_ldflags=set$/m);
});

test("one that's bigger than a device takes stops the build", async () => {
  await truncate(join(folder, "target/x86_64-unknown-linux-musl/release/mehd"), 1024 * 1024 * 1024 + 1);
  const { ok, said } = await send(["atlas"]);
  assert.ok(!ok, said);
  assert.match(said, /^mehd-linux-x64 is 1073741825 bytes, and no device takes more than 1073741824$/m);
  assert.deepEqual(await readdir(there), []);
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
  const slow = await send(["atlas"], { FAILS: "Connection timed out", CODE: "7" });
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
  await writeFile(own, `#!/bin/sh\n[ "$*" = "setup code --json" ] && printf '{\\n  "code": "K7Q4M2",\\n  "link": "%s"\\n}\\n' '${link}'\n`);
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
  const { ok, said } = await send(["atlas", "device", "remove", "Dana's $HOME"]);
  assert.ok(ok, said);
  assert.match(said, /asked: device\nasked: remove\nasked: Dana's \$HOME\n/);
});

for (const [what, asked, more, why] of [
  ["root", ["atlas"], { ID: "0" }, /not root/],
  ["a processor this computer can't build for", ["atlas"], { KIND: "Linux riscv64" }, /no mehd for Linux riscv64/],
  ["a device that does not say what it is", ["atlas"], { KIND: "" }, /no mehd for/],
  ["an option in place of a device", ["-oProxyCommand=x"], {}, /^mise send atlas .*\nmise send atlas --join /s],
]) {
  test(`${what} is refused before anything is copied`, async () => {
    const { ok, said } = await send(asked, more);
    assert.ok(!ok, said);
    assert.match(said, why);
    assert.deepEqual(await readdir(there), []);
  });
}
