import base64
import contextlib
import copy
import json
import math
import os
import select
import sys
import time

import bpy
import gpu
import imbuf
import numpy as np
from bpy.app.handlers import persistent
from mathutils import Euler, Matrix, Quaternion, Vector

ADDON, PORT = sys.argv[sys.argv.index("--") + 1 :]
sys.path.insert(0, ADDON)
from blender_mcp_addon import mcp_to_blender_server as server

WIDE, HIGH = 1280, 800
SEES = math.radians(40)
ROOM_AROUND = 1.15
QUALITY = 80
MOST_A_SECOND = 10
DRAWS_AT_MOST = 1 / 5
TURNS = math.radians(0.35)
ZOOMS = 0.0015
MOST_FRAMES = 4
NEARLY = 1e-4
SHARP_TAKES = 8
SHARPENS_WITHIN = 1.5
STILL_AFTER = 0.15
SLOW = 1
HAS_A_SHAPE = {"MESH", "CURVE", "SURFACE", "META", "FONT", "CURVES", "POINTCLOUD", "VOLUME", "GREASEPENCIL"}
SHADINGS = {"solid": "SOLID", "materials": "MATERIAL"}
SIDES = {
    "around": (62, 0, 40),
    "front": (90, 0, 0),
    "back": (90, 0, 180),
    "right": (90, 0, 90),
    "left": (90, 0, -90),
    "top": (0, 0, 0),
    "bottom": (180, 0, 0),
}
SHEET = ("around", "front", "right", "top")

hears, says = 3, 4
os.set_blocking(hears, False)


def say(**what):
    line = memoryview((json.dumps(what) + "\n").encode())
    while line:
        line = line[os.write(says, line) :]


class Look:
    def __init__(self, side="around", around=None):
        self.side, self.around = side, around
        self.turn, self.target, self.away = Quaternion(), Vector(), 10.0
        if side != "camera":
            self.turn = Euler([math.radians(angle) for angle in SIDES[side]]).to_quaternion()
            self.fit()

    def fit(self):
        corners = [corner for it in shapes(self.around) for corner in corners_of(it)]
        if not corners:
            return
        low = Vector(map(min, zip(*corners)))
        high = Vector(map(max, zip(*corners)))
        self.target = (low + high) / 2
        across = math.tan(SEES / 2)
        back = self.turn.inverted()
        seen = [back @ (corner - self.target) for corner in corners]
        self.away = max(
            NEARLY, *(at.z + ROOM_AROUND * max(abs(at.x), abs(at.y) * WIDE / HIGH) / across for at in seen)
        )

    def let_go(self):
        if self.side != "camera":
            self.side = None
            return
        self.side = None
        self.fit()
        camera = bpy.context.scene.camera
        if camera:
            place = camera.matrix_world
            self.turn = place.to_quaternion()
            self.away = max((place.translation - self.target).length, NEARLY)
            self.target = place.translation + self.turn @ Vector((0, 0, -self.away))

    def place(self):
        at = self.target + self.turn @ Vector((0, 0, self.away))
        turn = [math.degrees(angle) for angle in self.turn.to_euler()]
        return {"at": list(at), "turn": turn, "sees": round(math.degrees(SEES))}

    def matrices(self):
        scene = bpy.context.scene
        if self.side == "camera" and scene.camera:
            graph = bpy.context.evaluated_depsgraph_get()
            camera = scene.camera.evaluated_get(graph)
            return camera.matrix_world.inverted(), camera.calc_matrix_camera(graph, x=WIDE, y=HIGH)
        place = Matrix.Translation(self.target) @ self.turn.to_matrix().to_4x4()
        eye = place @ Matrix.Translation((0, 0, self.away))
        near, far = self.away / 200, self.away * 200
        scale = 1 / math.tan(SEES / 2)
        depth = near - far
        return eye.inverted(), Matrix(
            (
                (scale, 0, 0, 0),
                (0, scale * WIDE / HIGH, 0, 0),
                (0, 0, (far + near) / depth, 2 * far * near / depth),
                (0, 0, -1, 0),
            )
        )


def shapes(around=None):
    if around:
        one = bpy.data.objects.get(around)
        if one is None:
            raise ValueError(f"there's no object called {around}")
        return [one, *one.children_recursive]
    return [it for it in bpy.context.view_layer.objects if it and it.type in HAS_A_SHAPE and it.visible_get()]


def corners_of(it):
    return [it.matrix_world @ Vector(corner) for corner in it.bound_box]


def space_and_region():
    areas = [area for screen in bpy.data.screens for area in screen.areas]
    area = next((area for area in areas if area.type == "VIEW_3D"), None)
    if area is None:
        area = areas[0]
        area.type = "VIEW_3D"
    region = next(region for region in area.regions if region.type == "WINDOW")
    return area.spaces.active, region


class Studio:
    def __init__(self):
        gpu.init()
        self.off = gpu.types.GPUOffScreen(WIDE, HIGH)
        self.took = {"materials": math.inf}
        self.has_card = gpu.platform.device_type_get() != "SOFTWARE"

    def is_slow(self, shading):
        return self.took.get(shading, 0) > SLOW

    def takes_too_long(self):
        return not self.has_card and self.is_slow("solid")

    def can_sharpen(self, shading):
        return shading == "solid" and self.took.get(shading, math.inf) * SHARP_TAKES < SHARPENS_WITHIN

    def draw_well(self, look, shading):
        quick = self.draw(look, shading)
        return self.draw(look, shading, is_sharp=True) if self.can_sharpen(shading) else quick

    def draw(self, look, shading, is_sharp=False):
        began = time.monotonic()
        bpy.context.preferences.system.viewport_aa = "8" if is_sharp else "FXAA"
        space, region = space_and_region()
        space.overlay.show_overlays = False
        space.shading.type = SHADINGS[shading]
        space.shading.color_type = "MATERIAL"
        context = bpy.context
        self.off.draw_view3d(
            context.scene, context.view_layer, space, region, *look.matrices(), do_color_management=True
        )
        with self.off.bind():
            pixels = gpu.state.active_framebuffer_get().read_color(0, 0, WIDE, HIGH, 4, 0, "UBYTE")
        pixels.dimensions = WIDE * HIGH * 4
        if not is_sharp:
            self.took[shading] = time.monotonic() - began
        return np.array(pixels, dtype=np.uint8).reshape(HIGH, WIDE, 4)

    def close(self):
        self.off.free()


def jpeg(pixels):
    picture = imbuf.new((WIDE, HIGH))
    with picture.with_buffer(write=True) as buffer:
        np.asarray(buffer)[:, :, :3] = pixels[:, :, :3]
        np.asarray(buffer)[:, :, 3] = 255
    picture.file_type = "JPEG"
    picture.quality = QUALITY
    file = os.path.join(bpy.app.tempdir, "seen.jpg")
    imbuf.write(picture, filepath=file)
    picture.free()
    with open(file, "rb") as written:
        return base64.b64encode(written.read()).decode()


def sheet(four):
    whole = np.zeros((HIGH, WIDE, 4), dtype=np.uint8)
    high, wide = HIGH // 2, WIDE // 2
    for at, pixels in enumerate(four):
        small = pixels.reshape(high, 2, wide, 2, 4).mean(axis=(1, 3)).astype(np.uint8)
        down, across = 1 - at // 2, at % 2
        whole[down * high : (down + 1) * high, across * wide : (across + 1) * wide] = small
    return whole


class View:
    def __init__(self):
        self.studio = Studio()
        self.seen, self.own = Look(), None
        self.seen_shading, self.own_shading = "solid", None
        self.is_watched = False
        self.wants_next = False
        self.is_news = True
        self.is_drawing = self.is_slow = False
        self.may_sharpen = False
        self.may_draw_at = 0
        self.dragged = None
        self.heard = b""
        self.later = []
        self.told = None
        self.saved_at = None
        self.may_change = self.is_unsaved = self.was_saved = False
        self.is_over = False

    def sees(self):
        return self.own or self.seen, self.own_shading or self.seen_shading

    def file(self):
        return bpy.data.filepath

    def tell(self):
        if self.dragged:
            return
        look, shading = self.sees()
        about = {
            "file": self.file(),
            "unsaved": self.is_unsaved,
            "side": "agent" if self.own is None else look.side,
            "shading": shading,
            "slow": self.is_slow,
            "only_solid": self.studio.takes_too_long() and shading == "solid",
        }
        if about != self.told:
            self.told = about
            say(about=about)

    def waits(self):
        if self.later:
            return 0
        if not (self.is_watched and self.wants_next):
            return None
        return 0 if self.is_news else STILL_AFTER if self.may_sharpen else None

    def shows(self, is_whole, is_still=False):
        self.tell()
        is_sharp = is_still and self.may_sharpen and not self.is_news
        if not (self.is_watched and self.wants_next and (self.is_news or is_sharp)) or self.is_drawing:
            return
        began = time.monotonic()
        if not is_whole and began < self.may_draw_at:
            return
        look, shading = self.sees()
        self.is_slow = self.studio.is_slow(shading)
        self.tell()
        self.is_drawing = True
        try:
            picture = jpeg(self.studio.draw(look, shading, is_sharp))
        finally:
            self.is_drawing = self.is_slow = False
        self.wants_next = self.is_news = False
        self.may_sharpen = not is_sharp and self.studio.can_sharpen(shading)
        say(picture=picture, width=WIDE, height=HIGH)
        took = time.monotonic() - began
        self.may_draw_at = time.monotonic() + max(1 / MOST_A_SECOND, took / DRAWS_AT_MOST - took)

    def hear(self):
        while True:
            try:
                more = os.read(hears, 1 << 16)
            except BlockingIOError:
                break
            if not more:
                self.is_over = True
                break
            self.heard += more
        *lines, self.heard = self.heard.split(b"\n")
        for line in lines:
            said = json.loads(line)
            if "ask" in said:
                self.later.append(said)
            else:
                getattr(self, "on_" + said.pop("do"), lambda **_: None)(**said)

    def on_watch(self, **_):
        self.is_watched = self.wants_next = self.is_news = True

    def on_unwatch(self, **_):
        self.is_watched = False

    def on_next(self, **_):
        self.wants_next = True

    def on_mouse(self, x, y, button=None, held=None, **which):
        what = which["is"]
        if what == "down":
            self.dragged = (x, y, button)
        if self.dragged is None or what != "moved":
            if what == "up":
                self.dragged = None
            return
        was_x, was_y, button = self.dragged
        self.dragged = (x, y, button)
        look = self.takes_over()
        if button == "middle" or (held or {}).get("shift"):
            pixel = 2 * look.away * math.tan(SEES / 2) / WIDE
            look.target = look.target + look.turn @ Vector((was_x - x, y - was_y, 0)) * pixel
        else:
            around = Quaternion((0, 0, 1), (was_x - x) * TURNS)
            over = Quaternion((1, 0, 0), (was_y - y) * TURNS)
            look.turn = around @ look.turn @ over

    def on_wheel(self, dy, **_):
        self.takes_over().away *= math.exp(max(-1, min(1, dy * ZOOMS)))

    def takes_over(self):
        self.own = self.own or copy.copy(self.seen)
        self.own.let_go()
        self.is_news = True
        return self.own

    def on_press(self, button, choice=None, **_):
        if choice in SHADINGS:
            self.own_shading = choice
        elif choice in SIDES:
            self.own = Look(choice)
        elif choice == "agent":
            self.own = self.own_shading = None
        self.is_news = True

    def on_point(self, x, y, **_):
        say(pointed=self.what_is_at(x, y))

    def what_is_at(self, x, y):
        eye, lens = self.sees()[0].matrices()
        back = (lens @ eye).inverted()
        across, up = 2 * x / WIDE - 1, 1 - 2 * y / HIGH
        near, far = (back @ Vector((across, up, depth, 1)) for depth in (-1, 1))
        near, far = near.xyz / near.w, far.xyz / far.w
        graph = bpy.context.evaluated_depsgraph_get()
        is_there, at, _, _, it, _ = bpy.context.scene.ray_cast(graph, near, (far - near).normalized())
        if not is_there:
            return ""
        file = os.path.basename(self.file()) or "a file that isn't saved yet"
        place = ", ".join(f"{side:.3g}" for side in at)
        return f'{it.name}\nThey pointed at the object "{it.name}" in {file}, at ({place}).'

    def answers(self):
        waiting, self.later = self.later, []
        for said in waiting:
            its = said.pop("ask")
            try:
                say(answer=its, **getattr(self, "asked_" + said.pop("do"))(**said))
            except Exception as error:
                say(answer=its, error=str(error))
            self.is_news = True

    def asked_open(self, file):
        self.keeps_changes()
        if os.path.exists(file):
            self.loads(file)
            return {}
        bpy.ops.wm.read_homefile(use_empty=True, use_factory_startup=True)
        bpy.ops.wm.save_as_mainfile(filepath=file, check_existing=False)
        return {"is_new": True}

    def keeps_changes(self):
        if self.is_unsaved:
            raise ValueError(f"{self.name()} has changes that aren't saved. Save it, or drop them with blender_close")

    def name(self):
        return os.path.basename(self.file()) or "The open file"

    def loads(self, file):
        bpy.ops.wm.open_mainfile(filepath=file, load_ui=False, use_scripts=False)

    def was_loaded(self):
        self.is_saved()
        self.own = None
        self.seen = Look()
        self.is_news = True

    def is_saved(self):
        self.saved_at, self.was_saved, self.is_unsaved = self.on_disk(), True, False

    def on_disk(self):
        with contextlib.suppress(OSError):
            return os.stat(self.file()).st_mtime_ns
        return None

    def ran(self):
        if self.may_change:
            bpy.context.view_layer.update()
            self.may_change = False
            self.is_unsaved = self.is_unsaved or not self.was_saved
            bpy.ops.ed.undo_push(message="Script")
        self.is_news = True

    def asked_fresh(self, changes):
        self.may_change, self.was_saved = changes, False
        now = self.on_disk()
        if now is None or now == self.saved_at:
            return {}
        if self.is_unsaved:
            self.saved_at = now
            return {"note": f"{self.name()} also changed on disk. Saving now replaces what's there."}
        self.loads(self.file())
        return {"note": f"{self.name()} changed on disk, so it was opened again."}

    def asked_look(self, side="around", around=None, shading="solid", frames=()):
        scene = bpy.context.scene
        if side == "camera" and not scene.camera:
            raise ValueError("the scene has no camera")
        if side == "person":
            look, shading = self.sees()
            place = {} if look.side == "camera" else {"place": look.place()}
            return {"picture": jpeg(self.studio.draw_well(look, shading)), **place}
        self.seen, self.seen_shading = Look("around" if side == "sides" else side, around), shading
        if side == "sides":
            return {"picture": jpeg(sheet([self.studio.draw_well(Look(one, around), shading) for one in SHEET]))}
        if not frames:
            return {"picture": jpeg(self.studio.draw_well(self.seen, shading))}
        was = scene.frame_current
        drawn = []
        try:
            for frame in frames[:MOST_FRAMES]:
                scene.frame_set(frame)
                drawn.append(self.studio.draw_well(self.seen, shading))
        finally:
            scene.frame_set(was)
        return {"picture": jpeg(sheet(drawn) if len(drawn) > 1 else drawn[0])}

    def asked_close(self):
        self.keeps_changes()
        self.is_over = True
        return {}


bpy.context.preferences.filepaths.save_version = 0
bpy.ops.wm.read_homefile(use_empty=True, use_factory_startup=True)
view = View()


@persistent
def changed(*_):
    if view.is_drawing:
        return
    view.is_news = True
    view.is_unsaved = view.is_unsaved or view.may_change
    view.hear()
    view.shows(is_whole=False)


@persistent
def renders(*_):
    view.is_drawing = True


@persistent
def rendered(*_):
    view.is_drawing = False


@persistent
def loaded(*_):
    view.was_loaded()


@persistent
def saved(*_):
    view.is_saved()


bpy.app.handlers.depsgraph_update_post.append(changed)
bpy.app.handlers.render_init.append(renders)
bpy.app.handlers.render_complete.append(rendered)
bpy.app.handlers.render_cancel.append(rendered)
bpy.app.handlers.load_post.append(loaded)
bpy.app.handlers.save_post.append(saved)
server.start("127.0.0.1", int(PORT))
say(ready=True, card=view.studio.has_card)

while not view.is_over:
    ready, _, _ = select.select([server._state.sock, hears], [], [], view.waits())
    if server.poll_blocking(0):
        view.ran()
    view.hear()
    view.answers()
    view.shows(is_whole=True, is_still=not ready)
    view.tell()

server.stop()
view.studio.close()
