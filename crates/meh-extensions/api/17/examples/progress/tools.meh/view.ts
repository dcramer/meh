import type { Meh, ThreadActivity } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

const filter = document.querySelector<HTMLButtonElement>("#filter")!;
const list = document.querySelector("ul")!;
const status = document.querySelector("#status")!;
let activities: ThreadActivity[] = [];

const run = async (task: () => Promise<string | void>) => {
  try {
    status.textContent = (await task()) ?? "";
  } catch (error) {
    status.textContent = error instanceof Error ? error.message : `${error}`;
  }
};

const paragraph = (text: string) => Object.assign(document.createElement("p"), { textContent: text });

const button = (text: string, task: () => Promise<string | void>) => {
  const it = Object.assign(document.createElement("button"), { textContent: text });
  it.addEventListener("click", () => void run(task));
  return it;
};

const ask = async ({ title }: ThreadActivity) => {
  const result = await meh.run_action("ask", { about: title, confirm: `Ask how far "${title}" is?` });
  if (result.status === "done") return "It's asked";
  return "reason" in result ? result.reason : "";
};

const renderDetails = (activity: ThreadActivity) => {
  const steps = paragraph("");
  void run(async () => {
    const { groups } = await meh.thread_details(activity.thread);
    steps.textContent = groups.map((it) => `${it.title ?? it.prompt}: ${it.steps.length} steps`).join(", ");
  });
  const links = activity.pull_requests.map(({ number, url }) => button(`#${number}`, () => meh.open({ link: url })));
  return [steps, button("Open it", () => meh.open({ thread: activity.thread })), button("Ask how far it is", () => ask(activity)), ...links];
};

const renderRow = (activity: ThreadActivity) => {
  const { thread, title, state, plan } = activity;
  const row = document.createElement("li");
  const isOpen = meh.state === thread;
  const toggle = button(title, async () => {
    meh.set_state(isOpen ? undefined : thread);
    renderList();
  });
  toggle.setAttribute("aria-expanded", `${isOpen}`);
  row.append(toggle, paragraph(plan ? `${plan.done} of ${plan.total} steps` : state));
  if (plan) row.append(Object.assign(document.createElement("progress"), { max: plan.total, value: plan.done }));
  if (isOpen) row.append(...renderDetails(activity));
  return row;
};

const renderList = () => list.replaceChildren(...activities.map(renderRow));

meh.on_render(({ data, threads }) => {
  const isAll = data.only === "all";
  filter.textContent = isAll ? "Only what's working" : "Show all";
  filter.onclick = () => void run(() => meh.open({ at: isAll ? { only: "working" } : null, replace: true }));
  activities = threads?.items ?? [];
  renderList();
});
