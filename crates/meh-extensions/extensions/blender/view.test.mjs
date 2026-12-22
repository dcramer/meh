import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";

const PATIENCE_MS = 30_000;
const SERVER = `
import socket
from types import SimpleNamespace
_state = SimpleNamespace(sock=None)

def start(host, port):
    _state.sock = socket.create_server((host, port))

def stop():
    _state.sock.close()

def poll_blocking(timeout):
    _state.sock.settimeout(timeout)
    try:
        conn, _ = _state.sock.accept()
    except OSError:
        return False
    with conn:
        conn.setblocking(True)
        exec(conn.makefile().readline().encode().decode("unicode_escape"), {})
        conn.sendall(b"done")
    return True
`;
const GROWS = ["Body", "Nose"].map(
  (name, at) => `bpy.ops.mesh.primitive_cube_add(size=2, location=(0, 0, ${at * 3})); bpy.context.object.name = "${name}"; bpy.context.view_layer.update()`,
);

const folder = mkdtempSync(join(tmpdir(), "meh-blender-"));
const file = join(folder, "a.blend");
const said = [];
const port = 20_000 + (process.pid % 30_000);
let blender;
let last = 0;

const until = async (what) => {
  const by = Date.now() + PATIENCE_MS;
  for (;;) {
    const now = what();
    if (now) return now;
    assert.ok(Date.now() < by && blender.exitCode === null, `${JSON.stringify(said.at(-1))?.slice(0, 300)}`);
    await new Promise((done) => setTimeout(done, 10));
  }
};
const tell = (what) => blender.stdio[3].write(`${JSON.stringify(what)}\n`);
const ask = async (what, more) => {
  last += 1;
  const id = last;
  tell({ ask: id, do: what, ...more });
  const { answer, ...its } = await until(() => said.find((it) => it.answer === id));
  return its;
};
const runs = async (code, changes = true) => {
  const fresh = await ask("fresh", { changes });
  await new Promise((done) => connect(port, "127.0.0.1").on("data", done).write(`${`import bpy\n${code}`.replaceAll("\n", "\\n")}\n`));
  await until(() => said.findLast((it) => it.about));
  return fresh;
};
const about = () => said.findLast((it) => it.about)?.about;
const pictures = () => said.filter((it) => it.picture && !it.answer).length;

before(async () => {
  mkdirSync(join(folder, "blender_mcp_addon"));
  writeFileSync(join(folder, "blender_mcp_addon/__init__.py"), "");
  writeFileSync(join(folder, "blender_mcp_addon/mcp_to_blender_server.py"), SERVER);
  const view = join(import.meta.dirname, "view.py");
  const how = ["--background", "--factory-startup", "--python-exit-code", "1", "--python", view, "--", folder, port];
  blender = spawn("blender", how, { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"], env: { ...process.env, TMPDIR: folder } });
  for (const link of blender.stdio.slice(3)) link.on("error", () => {});
  createInterface({ input: blender.stdio[4] }).on("line", (line) => {
    const it = JSON.parse(line);
    said.push(it);
    if (it.picture && !it.answer) tell({ do: "next" });
  });
  await until(() => said.some((it) => it.ready));
});

after(() => {
  blender.kill("SIGKILL");
  rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
});

test("whoever watches sees it grow, even halfway through a script", async () => {
  assert.deepEqual(await ask("open", { file }), { is_new: true });
  tell({ do: "watch" });
  await until(() => pictures() === 1);
  await runs(GROWS.join("\nimport time; time.sleep(0.5)\n"));
  await until(() => pictures() >= 3 && about().unsaved);
});

test("a click finds what's there, also from the side somebody turned to", async () => {
  const points = async (x, y) => {
    const before = said.length;
    tell({ do: "point", x, y });
    return (await until(() => said.slice(before).find((it) => "pointed" in it))).pointed;
  };
  await ask("look", { side: "front" });
  assert.match(await points(640, 250), /^Nose\n.*"Nose" in a\.blend/);
  assert.match(await points(640, 550), /^Body\n/);
  assert.equal(await points(5, 5), "");
  tell({ do: "press", button: "view", choice: "top" });
  await until(() => about().side === "top");
  assert.match(await points(640, 400), /^Nose\n/);
  tell({ do: "mouse", is: "down", x: 100, y: 100, button: "left" });
  tell({ do: "mouse", is: "moved", x: 100, y: 200 });
  tell({ do: "mouse", is: "up", x: 100, y: 200, button: "left" });
  await until(() => about().side === null);
  const { place } = await ask("look", { side: "person" });
  assert.ok(Math.abs(Math.abs(place.turn[0]) - 35) < 1, JSON.stringify(place));
});

test("each choice is told before it's drawn, and then looks different", async () => {
  let last;
  for (const [kind, choice] of [["side", "front"], ["side", "top"], ["shading", "materials"], ["shading", "solid"]]) {
    const before = said.length;
    tell({ do: "press", button: "view", choice });
    const told = await until(() => said.slice(before).findIndex((it) => it.about?.[kind] === choice) + 1);
    const { picture } = await until(() => said.slice(before + told).find((it) => it.picture));
    assert.notEqual(picture, last, choice);
    last = picture;
  }
});

test("what isn't saved is never dropped, and reading changes nothing", async () => {
  assert.match((await ask("open", { file: join(folder, "b.blend") })).error, /aren't saved/);
  assert.match((await ask("close")).error, /aren't saved/);
  await runs("bpy.ops.wm.save_mainfile()");
  await until(() => !about().unsaved);
  await runs("len(bpy.data.objects)", false);
  await ask("look", {});
  assert.equal(about().unsaved, false);
});

test("a file that changed on disk is read again, unless it has changes here", async () => {
  const touches = () => utimesSync(file, new Date(), new Date(statSync(file).mtimeMs + 5000));
  touches();
  assert.match((await runs("pass", false)).note, /was opened again/);
  await runs(GROWS[0]);
  touches();
  assert.match((await runs("pass", false)).note, /Saving now replaces/);
});

test("it ends without a crash", async () => {
  await runs("bpy.ops.wm.save_mainfile()");
  const isOver = new Promise((done) => blender.once("exit", done));
  await ask("close");
  assert.equal(await isOver, 0);
});
