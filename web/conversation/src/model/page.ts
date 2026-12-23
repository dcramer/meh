import type { FromViewer, ViewerLook, ToViewer } from "../viewed-frame.ts";
import type { Look } from "../proto.ts";
import { wear } from "../wear.ts";
import { Shown } from "./shown.ts";

const root = document.documentElement;
const { look, name, isWhole } = JSON.parse(decodeURIComponent(location.hash.slice(1))) as ViewerLook;

const PLAY = "M4 2.5v11l9.5-5.5z";
const PAUSE = "M4 3h3v10H4zM9 3h3v10H9z";

function drawPlay(shown: Shown): HTMLButtonElement {
  const button = document.createElement("button");
  const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  icon.setAttribute("viewBox", "0 0 16 16");
  icon.append(shape);
  button.append(icon);
  const say = () => {
    button.title = shown.isPlaying ? "Pause" : "Play";
    button.setAttribute("aria-label", button.title);
    shape.setAttribute("d", shown.isPlaying ? PAUSE : PLAY);
  };
  button.onclick = () => (shown.playOrPause(), say());
  say();
  return button;
}

function say(words: string) {
  const line = document.createElement("p");
  line.textContent = words;
  document.body.replaceChildren(line);
}

const tell = (told: FromViewer) => parent.postMessage(told, "*");

async function start(file: ArrayBuffer) {
  const drawer = Shown.drawer();
  if (!drawer) return say("This device can't draw 3D here. Save the file to open it elsewhere.");
  try {
    const shown = await Shown.of(file, drawer, { isWhole });
    shown.canvas.setAttribute("role", "img");
    shown.canvas.setAttribute("aria-label", name);
    document.body.append(shown.canvas, ...(shown.moves ? [drawPlay(shown)] : []));
    shown.fill(document.body);
  } catch (error) {
    console.error(error);
    say("This model can't be shown. Save the file to open it elsewhere.");
  }
}

wear(root, look);
addEventListener("message", ({ source, data }) => {
  if (source !== parent) return;
  if (data?.method === "ui/notifications/host-context-changed") wear(root, data.params.look as Look);
  if (data?.method === "meh/file") {
    void start((data as ToViewer).file).then(() => requestAnimationFrame(() => requestAnimationFrame(() => tell({ method: "meh/shown" }))));
  }
});
addEventListener("DOMContentLoaded", () => tell({ method: "meh/ready" }));
