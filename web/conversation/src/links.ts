import { placesFor } from "./remote-host.ts";
import type { Send } from "./markdown-view.ts";

export const linkAt = (node: Element): string | null => node.closest<HTMLElement>("[data-url]")?.dataset.url ?? null;

export const goesOutside = (url: string, event?: MouseEvent | KeyboardEvent) => !!(event?.ctrlKey || event?.metaKey) && placesFor(url).browser;

export function openLink(url: string, send: Send, event?: MouseEvent | KeyboardEvent) {
  const outside = goesOutside(url, event);
  send({ call: "openLink", url, ...(outside && { outside }) });
}

export function linked<E extends HTMLElement>(node: E, url: string, send: Send): E {
  node.dataset.url = url;
  node.addEventListener("click", (event) => openLink(url, send, event));
  return node;
}
