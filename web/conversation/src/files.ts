import { kindOfFile, mimeOf } from "./cards/mime.ts";
import { el, icon, isNewTab } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import type { FileLink, Picture } from "./items.ts";
import { target } from "./markdown.ts";
import { drawCleared, wentWithThread } from "./media-store.ts";
import { registerCardTarget } from "./replies/text.ts";
import { bytes } from "./formatters.ts";

const LARGEST_VIEWED = 20 * 1024 * 1024;

function isViewedPicture(file: FileLink): boolean {
  const mime = file.mime || mimeOf(file.uri) || "";
  return kindOfFile(mime, file.uri, false) === "picture" && file.bytes !== undefined && file.bytes <= LARGEST_VIEWED;
}

export function filePictures(files: FileLink[]): Picture[] {
  return files.flatMap((file) => {
    const to = wentWithThread(file) ? null : target(file.uri);
    const path = to && "path" in to ? to.path : null;
    if (!path || !isViewedPicture(file)) return [];
    return [{ block: file, ref: { seq: 0, index: 0 }, key: path, by: "", path }];
  });
}

export function drawFiles(files: FileLink[], { send, look, hasPanel }: Pick<ViewContext, "send" | "look" | "hasPanel">): HTMLElement {
  const entries = files.map((file) => {
    const to = wentWithThread(file) ? null : target(file.uri);
    const path = to && "path" in to ? to.path : null;
    const picture: Picture | null =
      path && isViewedPicture(file)
        ? { block: file, ref: { seq: 0, index: 0 }, key: path, by: "", path }
        : null;
    return { file, path, picture };
  });
  const pictures = entries.flatMap(({ picture }) => (picture ? [picture] : []));
  return el("div", { class: "files" }, ...entries.map(({ file, path, picture }) => {
    if (wentWithThread(file)) return drawCleared(file.name, "noFile");
    const size = file.bytes === undefined ? "" : bytes(file.bytes);
    const about = [icon("file"), el("span", { class: "name" }, file.name), size && el("span", { class: "size" }, size)];
    if (!path) return el("span", { class: "file" }, ...about);
    const button = el(
      "button",
      {
        class: "file",
        title: path,
        label: [file.name, size].filter(Boolean).join(", "),
        onclick: (event) => {
          if (picture && !(hasPanel && isNewTab(event))) {
            const at = pictures.indexOf(picture);
            if (at >= 0) return look(pictures, at, button);
          }
          const inTab = hasPanel && isNewTab(event);
          send({ call: "openPanel", name: "file", detail: path, ...(inTab && { inTab: true }) });
        },
      },
      ...about,
    );
    registerCardTarget(button, { is: "file", path, name: file.name });
    return button;
  }));
}
