import re
import subprocess
import sys
import time
from pathlib import Path

import gi
import pyatspi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk

desktop = pyatspi.Registry.getDesktop(0)
limit = 30


def everything(node, depth=0):
    yield node, depth
    if depth < 60:
        for child in node:
            if child:
                yield from everything(child, depth + 1)


def shown():
    for app in desktop:
        if app and app.name == "meh-app":
            for node, depth in everything(app):
                if node.name and node.getState().contains(pyatspi.STATE_SHOWING):
                    yield node, depth


def find(name):
    start = name.removesuffix("*")
    is_it = name.__eq__ if start == name else lambda its: its.startswith(start)
    return next((node for node, _ in shown() if is_it(node.name)), None)


def asked(*command):
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def place(node):
    its = node.queryComponent().getExtents(pyatspi.WINDOW_COORDS)
    return its.x, its.y, its.width, its.height


def window():
    for each in re.findall(r"0x[0-9a-f]+", asked("xprop", "-root", "_NET_CLIENT_LIST")):
        try:
            pid = asked("xprop", "-id", each, "_NET_WM_PID").split()[-1]
            if not pid.isdigit() or "meh-app" not in Path(f"/proc/{pid}/comm").read_text():
                continue
            says = asked("xwininfo", "-id", each)
        except (OSError, subprocess.CalledProcessError):
            continue
        else:
            parts = ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height")
            return [int(re.search(rf"{part}: +(-?\d+)", says)[1]) for part in parts]
    sys.exit("the app has no window")


def is_in_sight(node):
    left, top, width, height = place(node)
    _, _, across, down = window()
    return 0 <= left + width / 2 < across and 0 <= top + height / 2 < down


def until(is_so, what):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        try:
            found = is_so()
            if found:
                return found
        except Exception as error:
            if "atspi" not in str(error).lower() and "dbus" not in str(error).lower():
                raise
        time.sleep(0.3)
    names = ", ".join(f"{node.getRoleName()} {node.name[:60]!r}" for node, _ in shown())
    sys.exit(f"{what} within {limit} seconds. On screen: {names}")


for step in sys.argv[1:]:
    does, _, name = step.partition(":")
    if does == "see":
        for node, depth in shown():
            print("  " * depth + node.getRoleName(), repr(node.name[:120]))
    elif does == "within":
        limit = int(name)
    elif does == "wait":
        until(lambda: find(name), f"{name!r} never came")
    elif does == "click":
        node = until(lambda: find(name), f"{name!r} never came")
        if not is_in_sight(node):
            sys.exit(f"{name!r} is out of sight, so a click wouldn't reach it")
        node.queryAction().doAction(0)
    elif does == "where":
        node = until(lambda: find(name), f"{name!r} never came")
        x, y, width, height = place(node)
        left, top, _, _ = window()
        print(left + x, top + y, width, height)
    elif does == "window":
        print(*window())
    elif does == "copied":
        clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        print(until(clipboard.wait_for_text, "nothing was copied"))
    else:
        sys.exit(f"don't know {step}")
