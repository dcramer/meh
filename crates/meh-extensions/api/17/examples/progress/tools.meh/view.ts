/// <reference lib="dom" />
import type { Meh, Work } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

const only = document.querySelector<HTMLButtonElement>("#only")!;
const list = document.querySelector("ul")!;
const says = document.querySelector("#says")!;
let shown: Work[] = [];

const tries = async (does: () => Promise<string | void>) => {
  try {
    says.textContent = (await does()) ?? "";
  } catch (error) {
    says.textContent = error instanceof Error ? error.message : `${error}`;
  }
};

const line = (text: string) => Object.assign(document.createElement("p"), { textContent: text });

const button = (text: string, does: () => Promise<string | void>) => {
  const it = Object.assign(document.createElement("button"), { textContent: text });
  it.addEventListener("click", () => void tries(does));
  return it;
};

const asks = async ({ title }: Work) => {
  const did = await meh.act("asks", { about: title, confirm: `Ask how far "${title}" is?` });
  return did.did === "done" ? "It's asked" : "why" in did ? did.why : "";
};

const more = (work: Work) => {
  const steps = line("");
  void tries(async () => {
    const { parts } = await meh.details(work.thread);
    steps.textContent = parts.map((it) => `${it.title ?? it.asked}: ${it.steps.length} steps`).join(", ");
  });
  const links = work.pull_requests.map(({ number, url }) => button(`#${number}`, () => meh.open({ link: url })));
  return [steps, button("Open it", () => meh.open({ thread: work.thread })), button("Ask how far it is", () => asks(work)), ...links];
};

const row = (work: Work) => {
  const { thread, title, state, plan } = work;
  const it = document.createElement("li");
  const isOpen = meh.kept === thread;
  const opens = button(title, async () => {
    meh.keep(isOpen ? undefined : thread);
    shows();
  });
  opens.setAttribute("aria-expanded", `${isOpen}`);
  it.append(opens, line(plan ? `${plan.done} of ${plan.of} steps` : state));
  if (plan) it.append(Object.assign(document.createElement("progress"), { max: plan.of, value: plan.done }));
  if (isOpen) it.append(...more(work));
  return it;
};

const shows = () => list.replaceChildren(...shown.map(row));

meh.draws(({ data, threads }) => {
  const isAll = data.only === "all";
  only.textContent = isAll ? "Only what's working" : "Show all";
  only.onclick = () => void tries(() => meh.open({ at: isAll ? { only: "working" } : null, replace: true }));
  shown = threads?.items ?? [];
  shows();
});
