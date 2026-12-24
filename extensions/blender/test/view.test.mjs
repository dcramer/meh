import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { until as comes } from "../../../scripts/until.mjs";

const skip = !process.env.PATH.split(delimiter).some((folder) => existsSync(join(folder, "blender"))) && "needs Blender";

const SERVER = `
import socket
from pathlib import Path
from types import SimpleNamespace
_state = SimpleNamespace(sock=None)

def start(host, port):
    _state.sock = socket.create_server((host, port))
    Path(__file__).with_name("port").write_text(str(_state.sock.getsockname()[1]))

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
const ANY_FREE = 0;
let blender;
let port;
let last = 0;

const until = (what) => comes(what, { goesOn: () => blender.exitCode === null, last: () => said.at(-1) });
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
  if (skip) return;
  mkdirSync(join(folder, "blender_mcp_addon"));
  writeFileSync(join(folder, "blender_mcp_addon/__init__.py"), "");
  writeFileSync(join(folder, "blender_mcp_addon/mcp_to_blender_server.py"), SERVER);
  const view = join(import.meta.dirname, "..", "view.py");
  const how = ["--background", "--factory-startup", "--python-exit-code", "1", "--python", view, "--", folder, ANY_FREE];
  blender = spawn("blender", how, { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"], env: { ...process.env, TMPDIR: folder } });
  for (const link of blender.stdio.slice(3)) link.on("error", () => {});
  createInterface({ input: blender.stdio[4] }).on("line", (line) => {
    const it = JSON.parse(line);
    said.push(it);
    if (it.picture && !it.answer) tell({ do: "next" });
  });
  await until(() => said.some((it) => it.ready));
  port = Number(readFileSync(join(folder, "blender_mcp_addon/port"), "utf8"));
});

after(() => {
  blender?.kill("SIGKILL");
  rmSync(folder, { recursive: true, force: true, maxRetries: 10 });
});

test("whoever watches sees it grow, even halfway through a script", { skip }, async () => {
  assert.deepEqual(await ask("open", { file }), { is_new: true });
  tell({ do: "watch" });
  await until(() => pictures() === 1);
  await runs(GROWS.join("\nimport time; time.sleep(0.5)\n"));
  await until(() => pictures() >= 3 && about().unsaved);
});

const points = async (x, y, clicks = 1) => {
  const before = said.length;
  tell({ do: "point", x, y, clicks });
  return (await until(() => said.slice(before).find((it) => "pointed" in it))).pointed;
};
const nextPicture = async (from) => (await until(() => said.slice(from).find((it) => it.picture && !it.answer))).picture;
const BALL = [1164, 116];
const AWAY = 66;

test("a click finds what's there, also from the side somebody turned to", { skip }, async () => {
  await ask("look", { side: "front" });
  assert.match(await points(640, 250), /^Nose\n.*"Nose" in a\.blend/);
  assert.match(await points(640, 550), /^Body\n/);
  assert.equal(await points(5, 5), "");
  assert.equal(await points(BALL[0], BALL[1] - AWAY), "");
  await until(() => about().side === "top");
  assert.match(await points(640, 400), /^Nose\n/);
  tell({ do: "mouse", is: "down", x: 100, y: 100, button: "left" });
  tell({ do: "mouse", is: "moved", x: 100, y: 200 });
  tell({ do: "mouse", is: "up", x: 100, y: 200, button: "left" });
  await until(() => about().side === null);
  const { place } = await ask("look", { side: "person" });
  assert.ok(Math.abs(Math.abs(place.turn[0]) - 35) < 1, JSON.stringify(place));
});

test("each choice is told before it's drawn, and then looks different", { skip }, async () => {
  let last;
  for (const [button, kind, is] of [["follow", "side", "agent"], ["materials", "shading", "materials"], ["solid", "shading", "solid"]]) {
    const before = said.length;
    tell({ do: "press", button });
    const told = await until(() => said.slice(before).findIndex((it) => it.about?.[kind] === is) + 1);
    const { picture } = await until(() => said.slice(before + told).find((it) => it.picture));
    assert.notEqual(picture, last, button);
    last = picture;
  }
  const { card } = said.find((it) => it.ready);
  assert.equal(about().only_solid, !card);
});

const followsFrom = async (side) => {
  await ask("look", { side });
  if (about().side !== "agent") tell({ do: "press", button: "follow" });
  await until(() => about().side === "agent");
};

test("the axis ball turns to a side, and all the way around when it's there already", { skip }, async () => {
  await followsFrom("front");
  const [x, y] = BALL;
  const turns = [[x, y - AWAY, "top"], [x, y + AWAY, "front"], [x + AWAY, y, "right"], [x, y, "left"]];
  for (const [x, y, side] of turns) {
    assert.equal(await points(x, y), "");
    await until(() => about().side === side);
  }
});

test("what you click is outlined until you click beside it", { skip }, async () => {
  await followsFrom("front");
  const looksAfter = async (x, y) => {
    const before = said.length;
    const pointed = await points(x, y);
    const from = before + said.slice(before).findIndex((it) => "pointed" in it);
    return [pointed, await nextPicture(from)];
  };
  const [, plain] = await looksAfter(5, 5);
  const [nose, outlined] = await looksAfter(640, 250);
  assert.match(nose, /^Nose\n/);
  assert.notEqual(outlined, plain);
  assert.deepEqual(await looksAfter(5, 5), ["", plain]);
});

test("hovering tells a part's shape, and you go on seeing it from the same place", { skip }, async () => {
  await followsFrom("front");
  await points(5, 5);
  const looks = async (more) => {
    const before = said.length;
    tell({ do: "point", x: 640, y: 250, asked: 9, ...more });
    return until(() => said.slice(before).find((it) => it.ask === 9));
  };
  const { place } = await ask("look", { side: "person" });
  for (const more of [{ over: true }, { boxed: true, clicks: 1 }]) {
    const { pointed, box, shape } = await looks(more);
    assert.match(pointed, /^Nose\n/);
    assert.equal(shape.length, 1);
    assert.ok(shape[0].length >= 8 && shape[0].length <= 16, `a cube has few corners: ${shape[0]}`);
    assert.ok(box.x < 640 && box.x + box.width > 640 && box.y < 250 && box.y + box.height > 250);
    assert.ok(box.width < 400 && box.height < 400, JSON.stringify(box));
  }
  assert.deepEqual((await looks({ x: 5, y: 5, over: true })).pointed, "");
  assert.deepEqual((await ask("look", { side: "person" })).place, place);
});

test("a double-click comes closer to a part, and beside it shows all again", { skip }, async () => {
  const far = async () => {
    const { place } = await ask("look", { side: "person" });
    return Math.abs(place.at[1]);
  };
  await followsFrom("front");
  const before = await far();
  assert.equal(await points(640, 250, 2), "");
  const closer = await far();
  assert.ok(closer < before * 0.8, `${closer} of ${before}`);
  await points(5, 5, 2);
  assert.ok(Math.abs((await far()) - before) < 0.01);
});

test("what isn't saved is never dropped, and reading changes nothing", { skip }, async () => {
  assert.match((await ask("open", { file: join(folder, "b.blend") })).error, /aren't saved/);
  assert.match((await ask("close")).error, /aren't saved/);
  assert.deepEqual(await ask("show", { to: folder }), {});
  const [model, copy] = ["model.glb", "copy.blend"].map((name) => join(folder, name));
  assert.equal(readFileSync(model).toString("latin1", 0, 4), "glTF");
  assert.ok(statSync(copy).size > 1000);
  assert.deepEqual([about().file, about().unsaved], [file, true], "a copy isn't saving it");
  assert.match((await ask("close")).error, /aren't saved/);
  await runs("bpy.ops.wm.save_mainfile()");
  await until(() => !about().unsaved);
  await runs("len(bpy.data.objects)", false);
  await ask("look", {});
  assert.equal(about().unsaved, false);
});

test("a file that changed on disk is read again, unless it has changes here", { skip }, async () => {
  const touches = () => utimesSync(file, new Date(), new Date(statSync(file).mtimeMs + 5000));
  touches();
  assert.match((await runs("pass", false)).note, /was opened again/);
  const { place: opened } = await ask("look", { side: "person" });
  await ask("look", {});
  const { place: looked } = await ask("look", { side: "person" });
  assert.deepEqual(opened, looked, "all of it is in view from the start");
  await runs(GROWS[0]);
  touches();
  assert.match((await runs("pass", false)).note, /Saving now replaces/);
});

test("it ends without a crash", { skip }, async () => {
  await runs("bpy.ops.wm.save_mainfile()");
  const isOver = new Promise((done) => blender.once("exit", done));
  await ask("close");
  assert.equal(await isOver, 0);
});
