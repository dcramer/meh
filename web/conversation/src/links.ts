import { placesFor } from "./remote-host.ts";
import type { Send } from "./markdown-view.ts";
import type { Id, Names } from "./proto.ts";

let titles: NonNullable<Names["threads"]> = {};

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

export function showThreadTitle(node: HTMLElement, thread: Id) {
  node.dataset.thread = thread;
  const title = titles[thread];
  if (title) node.textContent = title;
}

export function setThreadTitles({ threads = {} }: Names) {
  titles = threads;
  document.querySelectorAll<HTMLElement>("a[data-thread]").forEach((node) => showThreadTitle(node, node.dataset.thread!));
}
