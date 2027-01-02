import { el } from "./dom.ts";

let computer: string | null = null;
let isOffline = false;

export const onComputer = () => `on ${computer ?? "this device"}`;
export const isAway = () => isOffline;

const isLocal = (url: string) => /^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])$/.test(new URL(url).hostname);

export function placesFor(url: string): { browser: boolean; panel: boolean } {
  const isOnlyThere = isLocal(url) && computer !== null;
  return { browser: /^https?:/.test(url) && !isOnlyThere, panel: /^http:\/\/[^/@]*(?:\/|$)/.test(url) && isLocal(url) };
}

export function whose(url: string, label: string): HTMLElement | null {
  if (!isLocal(url)) return null;
  const { host } = new URL(url);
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
  node.textContent = isOffline && computer ? `${computer} is offline.` : "Couldn't load content.";
}

function say(node: HTMLElement) {
  const { host } = node.dataset;
  node.textContent = computer === null ? "" : host ? ` (${host} on ${computer})` : ` on ${computer}`;
}
