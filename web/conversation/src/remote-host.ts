import { el } from "./dom.ts";
import { address } from "./formatters.ts";
import type { Tell } from "./proto.ts";

let computer: string | null = null;
let isOffline = false;
let localHost: string | null = null;
let opensPorts = true;

export const onComputer = () => `on ${computer ?? "this device"}`;
export const isAway = () => isOffline;

const isLocal = (url: string) => {
  const { hostname } = new URL(url);
  return hostname === localHost || /^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])$/.test(hostname);
};

export function placesFor(url: string): { browser: boolean; panel: boolean } {
  const isReached = !isLocal(url) || (opensPorts && (computer === null || /^http:/.test(url)));
  return { browser: /^https?:/.test(url) && isReached, panel: /^http:\/\/[^/@]*(?:\/|$)/.test(url) && isLocal(url) };
}

export function shownAddress(url: string): string {
  const shown = address(url);
  if (!localHost || !/^http:/.test(url) || !isLocal(url)) return shown;
  return shown.replace(/^(?:\[[^\]]*\]|[^:/?#]+)/, localHost);
}

export function whose(link: HTMLElement, url: string): HTMLElement | null {
  if (!isLocal(url)) return null;
  if (address(link.textContent.trim()) === address(url)) {
    followHost(innermost(link), url);
    return null;
  }
  const node = el("span", {});
  followHost(node, url);
  return node;
}

export function followHost(node: HTMLElement, url: string, label = node.textContent) {
  if (!isLocal(url)) return;
  node.classList.add("local");
  [node.dataset.local, node.dataset.label] = [url, label];
  say(node);
}

function innermost(node: HTMLElement): HTMLElement {
  const only = node.childNodes.length === 1 && node.firstElementChild;
  return only ? innermost(only as HTMLElement) : node;
}

export function whyNot(): HTMLElement {
  const node = el("span", { class: "why-not" });
  sayWhyNot(node);
  return node;
}

export type Computer = Omit<Extract<Tell, { tell: "computer" }>, "tell">;

export function setComputer(next: Computer) {
  ({ name: computer, isOffline, localHost, opensPorts } = next);
  document.querySelectorAll<HTMLElement>(".local").forEach(say);
  document.querySelectorAll<HTMLElement>(".why-not").forEach(sayWhyNot);
}

function sayWhyNot(node: HTMLElement) {
  node.textContent = isOffline && computer ? `${computer} is offline.` : "Couldn't load content.";
}

function say(node: HTMLElement) {
  const { local, label } = node.dataset;
  const shown = shownAddress(local!);
  const isNamed = localHost !== null && /^http:/.test(local!);
  const where = computer !== null && !isNamed ? ` on ${computer}` : "";
  if (label) node.textContent = (isNamed ? shown : label) + where;
  else node.textContent = computer === null ? "" : ` (${shown}${where})`;
}
