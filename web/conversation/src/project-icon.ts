import { badgeIcon, el } from "./dom.ts";
import { whenBack } from "./media-store.ts";
import type { ProjectIcon, ProjectIconImage } from "./proto.ts";

function loadIconImage(tile: HTMLElement, image: ProjectIconImage) {
  const img = el("img", { class: "project-tile-img" });
  img.alt = "";
  img.draggable = false;
  img.decoding = "async";
  const show = () => {
    if (img.parentElement !== tile) return;
    tile.classList.add("has-image");
  };
  img.onload = show;
  img.onerror = () => {
    img.remove();
    tile.classList.remove("has-image");
    whenBack(tile, () => {
      if (tile.isConnected) loadIconImage(tile, image);
    });
  };
  img.src = `/icon/${encodeURIComponent(image.sum)}`;
  tile.append(img);
  if (img.complete && img.naturalWidth > 0) show();
}

export function projectIconKey(icon: ProjectIcon): string {
  if (icon.kind === "chat") return "c";
  const image = icon.image ? `:${icon.image.sum}:${icon.image.fades_on_dark ? 1 : 0}:${icon.image.fades_on_light ? 1 : 0}` : "";
  return `m:${icon.label}:${icon.tint}:${icon.glyph ?? ""}${image}`;
}

export function projectTile(icon: ProjectIcon): HTMLElement {
  if (icon.kind === "chat") {
    const tile = el("span", { class: "project-tile is-chat" }, badgeIcon("message-circle"));
    tile.setAttribute("aria-hidden", "true");
    return tile;
  }
  const classes = ["project-tile"];
  if (!icon.glyph && icon.label.length > 1) classes.push("is-pair");
  if (icon.image?.fades_on_dark) classes.push("fades-dark");
  if (icon.image?.fades_on_light) classes.push("fades-light");
  const tile = el("span", { class: classes.join(" ") }, el("span", { class: "project-tile-label" }, icon.glyph ? badgeIcon(icon.glyph) : icon.label));
  const tint = ((icon.tint % 6) + 6) % 6;
  tile.style.setProperty("--tile-bg", `var(--project-${tint}-bg)`);
  tile.style.setProperty("--tile-fg", `var(--project-${tint}-fg)`);
  tile.setAttribute("aria-hidden", "true");
  if (icon.image) loadIconImage(tile, icon.image);
  return tile;
}
