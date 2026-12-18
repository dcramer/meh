import { el } from "./dom.ts";

let computer: string | null = null;

export function whose(url: string, label: string): HTMLElement | null {
  const { host, hostname } = new URL(url);
  if (!/^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])$/.test(hostname)) return null;
  const node = el("span", { class: "local" });
  node.dataset.host = label.includes(host) ? "" : host;
  say(node);
  return node;
}

export function setComputer(next: string | null) {
  computer = next;
  document.querySelectorAll<HTMLElement>(".local").forEach(say);
}

function say(node: HTMLElement) {
  const { host } = node.dataset;
  node.textContent = computer === null ? "" : host ? ` (${host} on ${computer})` : ` on ${computer}`;
}
