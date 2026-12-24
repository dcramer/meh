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
STILL_AT_MOST = 0.6
SMOOTH = 1 / 20
TOO_SLOW_TO_TRY = 0.2
LIGHTER = 2
SLOW = 1
GLIDES_FOR = 0.22
GLIDES_UNDER = 0.1
BALL, BALL_AT = 96, (WIDE - 116, 116)
KNOB, KNOB_AWAY = 20, 66
FACES = 0.99
ORANGE = (245, 160, 64)
OUTLINE = 4
SKIPS = 2
STRAIGHT = 1
SPECK = 8
HAS_A_SHAPE = {"MESH", "CURVE", "SURFACE", "META", "FONT", "CURVES", "POINTCLOUD", "VOLUME", "GREASEPENCIL"}
SHADINGS = {"solid": "SOLID", "materials": "MATERIAL"}
ALIKE = "alike"
LIKE_MATERIALS = ("TEXTURE", "paint.sl")
SIDES = {
    "around": (62, 0, 40),
    "front": (90, 0, 0),
    "back": (90, 0, 180),
    "right": (90, 0, 90),
    "left": (90, 0, -90),
    "top": (0, 0, 0),
    "bottom": (180, 0, 0),
}
AXES = {
    "right": ((1, 0, 0), (240, 72, 90), "X"),
    "left": ((-1, 0, 0), (240, 72, 90), None),
    "back": ((0, 1, 0), (131, 193, 47), "Y"),
    "front": ((0, -1, 0), (131, 193, 47), None),
    "top": ((0, 0, 1), (63, 143, 240), "Z"),
    "bottom": ((0, 0, -1), (63, 143, 240), None),
}
LETTERS = {
    "X": (((-5, -7), (5, 7)), ((-5, 7), (5, -7))),
    "Y": (((-5, -7), (0, 0)), ((5, -7), (0, 0)), ((0, 0), (0, 7))),
    "Z": (((-5, -7), (5, -7)), ((5, -7), (-5, 7)), ((-5, 7), (5, 7))),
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
            self.turn = turned_to(side)
            self.fit(shapes(around))

    def fit(self, all):
        corners = [corner for it in all for corner in corners_of(it)]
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
        self.fit(shapes())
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


def turned_to(side):
    return Euler([math.radians(angle) for angle in SIDES[side]]).to_quaternion()


def knobs(look):
    eye = look.matrices()[0].to_quaternion()
    all = [(eye @ Vector(axis), side, color, letter) for side, (axis, color, letter) in AXES.items()]
    return sorted(all, key=lambda knob: knob[0].z)


def knob_at(look, x, y):
    x, y = x - BALL_AT[0], y - BALL_AT[1]
    if math.hypot(x, y) > BALL:
        return None
    ways = {side: way for way, side, *_ in knobs(look)}
    away = {side: math.hypot(way.x * KNOB_AWAY - x, -way.y * KNOB_AWAY - y) for side, way in ways.items()}
    under = [side for side in ways if away[side] <= KNOB]
    side = under[-1] if under else min((side for side in ways if ways[side].z > -NEARLY), key=away.get)
    if ways[side].z < FACES:
        return side
    return next(other for other in ways if ways[other].z < -FACES)


def paint_ball(pixels, look):
    smaller = WIDE // pixels.shape[1]
    left, top, wide = (BALL_AT[0] - BALL) // smaller, (BALL_AT[1] - BALL) // smaller, 2 * BALL // smaller
    part = pixels[::-1][top : top + wide, left : left + wide, :3]
    down, across = (np.mgrid[0:wide, 0:wide] + 0.5) * smaller - BALL
    whole = part.astype(np.float32)

    def paint(away, reach, color, opacity=1):
        cover = (np.clip((reach - away) / smaller + 0.5, 0, 1) * opacity)[..., None]
        whole[:] = whole * (1 - cover) + np.array(color, dtype=np.float32) * cover

    def from_line(ax, ay, bx, by):
        dx, dy = bx - ax, by - ay
        along = np.clip(((across - ax) * dx + (down - ay) * dy) / max(dx * dx + dy * dy, NEARLY), 0, 1)
        return np.hypot(across - ax - along * dx, down - ay - along * dy)

    paint(np.hypot(across, down), BALL, (255, 255, 255), 0.08)
    for way, _, color, letter in knobs(look):
        x, y = way.x * KNOB_AWAY, -way.y * KNOB_AWAY
        opacity = 0.65 if way.z < -0.1 else 1
        away = np.hypot(across - x, down - y)
        if letter:
            paint(from_line(0, 0, x, y), 3, color, opacity)
            paint(away, KNOB, color, opacity)
            for (ax, ay), (bx, by) in LETTERS[letter]:
                paint(from_line(x + ax, y + ay, x + bx, y + by), 1.8, (17, 17, 17), opacity)
        else:
            paint(away, KNOB, (61, 61, 61), opacity)
            paint(np.abs(away - KNOB + 2), 2, color, opacity)
    part[:] = whole.astype(np.uint8)


def paint_outline(pixels, mask):
    smaller = WIDE // pixels.shape[1]
    mask = mask[::smaller, ::smaller]
    grown = mask.copy()
    for _ in range(OUTLINE // smaller):
        was = grown.copy()
        grown[1:] |= was[:-1]
        grown[:-1] |= was[1:]
        grown[:, 1:] |= was[:, :-1]
        grown[:, :-1] |= was[:, 1:]
    pixels[grown & ~mask, :3] = ORANGE


def edges_of(mask):
    padded = np.pad(mask, 1)
    inside, above, left = padded[1:, 1:], padded[:-1, 1:], padded[1:, :-1]
    goes = {}
    for begins, (from_y, from_x), (to_y, to_x) in [
        (inside & ~above, (0, 0), (0, 1)),
        (above & ~inside, (0, 1), (0, 0)),
        (inside & ~left, (1, 0), (0, 0)),
        (left & ~inside, (0, 0), (1, 0)),
    ]:
        for y, x in np.argwhere(begins).tolist():
            goes.setdefault((x + from_x, y + from_y), []).append((x + to_x, y + to_y))
    return goes


def straightened(corners):
    points = np.array(corners, dtype=float)
    keeps = {0, len(points) - 1}
    parts = [(0, len(points) - 1)]
    while parts:
        first, last = parts.pop()
        if last - first < 2:
            continue
        way = points[last] - points[first]
        away = points[first + 1 : last] - points[first]
        long = np.hypot(*way)
        off = np.abs(way[0] * away[:, 1] - way[1] * away[:, 0]) / long if long else np.hypot(away[:, 0], away[:, 1])
        most = int(off.argmax())
        if off[most] > STRAIGHT:
            middle = first + 1 + most
            keeps.add(middle)
            parts += [(first, middle), (middle, last)]
    return points[sorted(keeps)][:-1]


def outline_of(mask):
    goes = edges_of(mask[::-SKIPS, ::SKIPS])
    outline = []
    while goes:
        first = at = next(iter(goes))
        corners = [first]
        while True:
            ways = goes[at]
            to = ways.pop()
            if not ways:
                del goes[at]
            corners.append(to)
            at = to
            if at == first:
                break
        if len(corners) > SPECK:
            outline.append((straightened(corners) * SKIPS).ravel().round(1).tolist())
    return outline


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
        self.light = gpu.types.GPUOffScreen(WIDE // LIGHTER, HIGH // LIGHTER)
        self.mask = gpu.types.GPUOffScreen(WIDE, HIGH)
        self.fills = gpu.shader.from_builtin("UNIFORM_COLOR")
        self.took = {"materials": math.inf}
        self.has_card = gpu.platform.device_type_get() != "SOFTWARE"

    def quickly(self, shading):
        return ALIKE if shading == "materials" and not self.has_card else shading

    def is_slow(self, shading):
        return self.took.get(shading, 0) > SLOW

    def can_sharpen(self, shading):
        return shading != "materials" and self.took.get(shading, math.inf) * SHARP_TAKES < SHARPENS_WITHIN

    def draw_well(self, look, shading):
        quick = self.draw(look, shading)
        return self.draw(look, shading, is_sharp=True) if self.can_sharpen(shading) else quick

    def draw(self, look, shading, is_sharp=False, is_light=False):
        began = time.monotonic()
        off = self.light if is_light else self.off
        bpy.context.preferences.system.viewport_aa = "8" if is_sharp else "FXAA"
        space, region = space_and_region()
        space.overlay.show_overlays = False
        space.shading.type = "SOLID" if is_light else SHADINGS.get(shading, "SOLID")
        if space.shading.type == "SOLID":
            space.shading.light = "STUDIO"
            space.shading.color_type, space.shading.studio_light = ("MATERIAL", "Default") if shading == "solid" else LIKE_MATERIALS
        context = bpy.context
        off.draw_view3d(
            context.scene, context.view_layer, space, region, *look.matrices(), do_color_management=True
        )
        with off.bind():
            pixels = gpu.state.active_framebuffer_get().read_color(0, 0, off.width, off.height, 4, 0, "UBYTE")
        pixels.dimensions = off.width * off.height * 4
        if not is_sharp and not is_light:
            self.took[shading] = time.monotonic() - began
        return np.array(pixels, dtype=np.uint8).reshape(off.height, off.width, 4)

    def covers(self, batch, place, look):
        eye, lens = look.matrices()
        with self.mask.bind():
            frame = gpu.state.active_framebuffer_get()
            frame.clear(color=(0, 0, 0, 0))
            with gpu.matrix.push_pop(), gpu.matrix.push_pop_projection():
                gpu.matrix.load_projection_matrix(lens)
                gpu.matrix.load_matrix(eye @ place)
                self.fills.uniform_float("color", (1, 1, 1, 1))
                batch.draw(self.fills)
            pixels = frame.read_color(0, 0, WIDE, HIGH, 4, 0, "UBYTE")
        pixels.dimensions = WIDE * HIGH * 4
        return np.array(pixels, dtype=np.uint8).reshape(HIGH, WIDE, 4)[:, :, 0] > 127

    def close(self):
        self.off.free()
        self.light.free()
        self.mask.free()


class Picked:
    def __init__(self, it, place):
        self.name = it.name
        self.place = None if place == it.matrix_world else place.copy()
        self.batch = None

    def is_of(self, it, place):
        return self.name == it.name and self.place == (None if place == it.matrix_world else place)

    def traced(self):
        it = bpy.data.objects.get(self.name)
        if it is None:
            return None
        if self.batch is None:
            evaluated = it.evaluated_get(bpy.context.evaluated_depsgraph_get())
            mesh = evaluated.to_mesh()
            mesh.calc_loop_triangles()
            points = np.empty(len(mesh.vertices) * 3, dtype=np.float32)
            faces = np.empty(len(mesh.loop_triangles) * 3, dtype=np.int32)
            mesh.vertices.foreach_get("co", points)
            mesh.loop_triangles.foreach_get("vertices", faces)
            evaluated.to_mesh_clear()
            shape = gpu.types.GPUVertFormat()
            shape.attr_add(id="pos", comp_type="F32", len=3, fetch_mode="FLOAT")
            corners = gpu.types.GPUVertBuf(shape, len(points) // 3)
            corners.attr_fill("pos", points.reshape(-1, 3))
            order = gpu.types.GPUIndexBuf(type="TRIS", seq=faces.reshape(-1, 3))
            self.batch = gpu.types.GPUBatch(type="TRIS", buf=corners, elem=order)
        return self.batch, self.place or it.matrix_world


def jpeg(pixels):
    high, wide = pixels.shape[:2]
    picture = imbuf.new((wide, high))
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
        self.is_drawing = self.is_slow = self.is_copying = False
        self.may_sharpen = self.is_light = self.has_moved = self.takes_its_time = False
        self.took, self.bits = {}, {}
        self.fits = math.inf
        self.moved_at = -math.inf
        self.may_draw_at = 0
        self.dragged = None
        self.picked = self.over = None
        self.glides = None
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
        }
        if about != self.told:
            self.told = about
            say(about=about)

    def waits(self):
        if self.later:
            return 0
        if not (self.is_watched and self.wants_next):
            return None
        if self.is_news:
            return 0
        if self.dragged or not self.may_sharpen:
            return None
        return max(STILL_AFTER, min(self.takes(), STILL_AT_MOST)) if self.is_light else STILL_AFTER

    def draws(self):
        shading = self.sees()[1]
        return shading if self.takes_its_time else self.studio.quickly(shading)

    def takes(self):
        shading = self.draws()
        return max(self.took.get(shading, math.inf), self.bits.get(shading, 0) / self.fits)

    def moves(self):
        return self.dragged or self.glides or time.monotonic() - self.moved_at < STILL_AFTER

    def shows(self, is_whole, is_still=False):
        self.tell()
        is_better = is_still and self.may_sharpen and not self.is_news
        if not (self.is_watched and self.wants_next and (self.is_news or is_better)) or self.is_drawing:
            return
        began = time.monotonic()
        if not is_whole and began < self.may_draw_at:
            return
        look, shading = self.sees()[0], self.draws()
        moves = bool(not is_better and self.moves())
        too_slow = SMOOTH if self.has_moved else TOO_SLOW_TO_TRY
        was_light = self.is_light
        self.is_light = moves and (self.is_light or self.takes() > too_slow)
        self.has_moved = moves
        is_sharp = is_better and not was_light and self.studio.can_sharpen(shading)
        self.is_slow = not self.is_light and self.studio.is_slow(shading)
        self.tell()
        self.is_drawing = True
        try:
            goes_on = self.glide(look, shading)
            pixels = self.studio.draw(look, shading, is_sharp, self.is_light)
            self.paint(pixels, look)
            picture = jpeg(pixels)
        finally:
            self.is_drawing = self.is_slow = False
        self.wants_next, self.is_news = False, goes_on
        self.may_sharpen = self.is_light or not is_sharp and self.studio.can_sharpen(shading)
        say(picture=picture, width=WIDE, height=HIGH)
        took = time.monotonic() - began
        if not self.is_light and not is_sharp:
            self.took[shading], self.bits[shading] = took, len(picture) * 6
        self.may_draw_at = time.monotonic() + max(1 / MOST_A_SECOND, took / DRAWS_AT_MOST - took)

    def paint(self, pixels, look):
        traced = None
        if self.picked:
            with contextlib.suppress(RuntimeError):
                traced = self.picked.traced()
        if traced:
            paint_outline(pixels, self.studio.covers(*traced, look))
        paint_ball(pixels, look)

    def glides_to(self, turn=None, target=None, away=None):
        look = self.own
        ends = (turn or look.turn, target or look.target, away or look.away)
        self.glides = (time.monotonic(), (look.turn, look.target, look.away), ends)
        self.is_news = True

    def glide(self, look, shading):
        if not self.glides or look is not self.own:
            self.glides = None
            return False
        began, (turn, target, away), ends = self.glides
        done = min(1, (time.monotonic() - began) / GLIDES_FOR)
        is_quick = self.is_light or self.studio.took.get(shading, math.inf) <= GLIDES_UNDER
        if done == 1 or not is_quick:
            look.turn, look.target, look.away = ends
            self.glides = None
            return False
        eased = 1 - (1 - done) ** 3
        look.turn = turn.slerp(ends[0], eased)
        look.target = target.lerp(ends[1], eased)
        look.away = away + (ends[2] - away) * eased
        return True

    def settle(self):
        if self.glides and self.own:
            self.own.turn, self.own.target, self.own.away = self.glides[2]
        self.glides = None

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
        self.settle()
        self.is_watched = False

    def on_next(self, **_):
        self.wants_next = True

    def on_fits(self, bits=math.inf, **_):
        self.fits = bits or math.inf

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
        self.moved_at = time.monotonic()
        if button == "middle" or (held or {}).get("shift"):
            pixel = 2 * look.away * math.tan(SEES / 2) / WIDE
            look.target = look.target + look.turn @ Vector((was_x - x, y - was_y, 0)) * pixel
        else:
            around = Quaternion((0, 0, 1), (was_x - x) * TURNS)
            over = Quaternion((1, 0, 0), (was_y - y) * TURNS)
            look.turn = around @ look.turn @ over

    def is_let_go(self):
        self.settle()
        self.dragged, self.moved_at = None, -math.inf

    def on_wheel(self, dy, **_):
        self.takes_over().away *= math.exp(max(-1, min(1, dy * ZOOMS)))
        self.moved_at = time.monotonic()

    def takes_over(self):
        self.settle()
        self.own = self.own or copy.copy(self.seen)
        self.own.let_go()
        self.is_news, self.takes_its_time = True, False
        return self.own

    def on_press(self, button, **_):
        self.is_let_go()
        self.takes_its_time = button in SHADINGS
        if button in SHADINGS:
            self.own_shading = button
        elif button == "follow" and self.own:
            self.own = self.own_shading = None
        elif button == "follow":
            self.takes_over()
        elif button == "all":
            self.comes_closer(None)
        self.is_news = True

    def names(self, x, y, asked):
        found = self.found_at(x, y) if knob_at(self.sees()[0], x, y) is None else None
        if not found:
            return say(pointed="", ask=asked)
        at, it, place = found
        if not self.over or not self.over.is_of(it, place):
            self.over = Picked(it, place)
        traced = self.over.traced()
        shape = outline_of(self.studio.covers(*traced, self.sees()[0])) if traced else []
        across = [side for part in shape for side in part[::2]]
        down = [side for part in shape for side in part[1::2]]
        box = None
        if shape:
            box = {"x": min(across), "y": min(down), "width": max(across) - min(across), "height": max(down) - min(down)}
        say(pointed=self.words_for(at, it), ask=asked, box=box, shape=shape)

    def on_point(self, x, y, clicks=1, over=False, boxed=False, asked=None, **_):
        if over:
            return self.names(x, y, asked)
        self.settle()
        side = knob_at(self.sees()[0], x, y)
        if boxed and not side and clicks < 2:
            return self.names(x, y, asked)
        pointed = ""
        if side:
            self.takes_over().side = side
            self.glides_to(turn=turned_to(side))
        elif clicks > 1:
            self.comes_closer(self.found_at(x, y))
        else:
            found = self.found_at(x, y)
            self.picked = Picked(found[1], found[2]) if found else None
            pointed = self.words_for(*found[:2]) if found else ""
        self.is_news = True
        say(pointed=pointed, ask=asked)

    def comes_closer(self, found):
        look = self.takes_over()
        closer = copy.copy(look)
        closer.fit([found[1]] if found else shapes())
        self.glides_to(target=closer.target, away=closer.away)

    def found_at(self, x, y):
        eye, lens = self.sees()[0].matrices()
        back = (lens @ eye).inverted()
        across, up = 2 * x / WIDE - 1, 1 - 2 * y / HIGH
        near, far = (back @ Vector((across, up, depth, 1)) for depth in (-1, 1))
        near, far = near.xyz / near.w, far.xyz / far.w
        graph = bpy.context.evaluated_depsgraph_get()
        is_there, at, _, _, it, place = bpy.context.scene.ray_cast(graph, near, (far - near).normalized())
        return (at, it.original, place) if is_there else None

    def words_for(self, at, it):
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
        self.is_let_go()
        self.is_saved()
        bpy.context.view_layer.update()
        self.own = self.picked = self.over = self.glides = None
        self.seen = Look()
        self.is_news, self.takes_its_time = True, False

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
            self.settle()
            look, shading = self.sees()
            place = {} if look.side == "camera" else {"place": look.place()}
            return {"picture": jpeg(self.studio.draw_well(look, shading)), **place}
        self.seen, self.seen_shading = Look("around" if side == "sides" else side, around), shading
        self.takes_its_time = False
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

    def asked_show(self, to):
        if not shapes():
            raise ValueError("the scene has nothing in it to show")
        bpy.ops.export_scene.gltf(filepath=os.path.join(to, "model.glb"), export_format="GLB", export_apply=True, use_visible=True)
        self.is_copying = True
        try:
            bpy.ops.wm.save_as_mainfile(filepath=os.path.join(to, "copy.blend"), copy=True, compress=True, check_existing=False)
        finally:
            self.is_copying = False
        return {}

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
    view.is_news, view.takes_its_time = True, False
    for known in filter(None, (view.picked, view.over)):
        known.batch = None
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
    if not view.is_copying:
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
