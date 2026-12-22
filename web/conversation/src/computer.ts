import { el } from "./dom.ts";

let computer: string | null = null;
let isOffline = false;

export const onComputer = () => `on ${computer ?? "this device"}`;
export const isAway = () => isOffline;

export function whose(url: string, label: string): HTMLElement | null {
  const { host, hostname } = new URL(url);
  if (!/^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])$/.test(hostname)) return null;
  const node = el("span", { class: "local" });
  node.dataset.host = label.includes(host) ? "" : host;
  say(node);
  return node;
}

export function whyNot(): HTMLElement {
  const node = el("span", { class: "why-not" });
  sayWhyNot(node);
  return node;
}

export function setComputer(next: string | null, isOff: boolean) {
  [computer, isOffline] = [next, isOff];
  document.querySelectorAll<HTMLElement>(".local").forEach(say);
  document.querySelectorAll<HTMLElement>(".why-not").forEach(sayWhyNot);
}

function sayWhyNot(node: HTMLElement) {
  node.textContent = isOffline && computer ? `${computer} is offline.` : "Couldn't load this.";
}

function say(node: HTMLElement) {
  const { host } = node.dataset;
  node.textContent = computer === null ? "" : host ? ` (${host} on ${computer})` : ` on ${computer}`;
}
