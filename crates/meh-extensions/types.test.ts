import { extension, ui, type Account, type AccountPage, type Asks, type Box, type Button, type Chart, type ClickedThread, type Extension, type IconName, type Meh, type Motion, type OpenTarget, type Page, type PageDestination, type PageRenderOptions, type Platform, type Project, type Radius, type Row, type RowTiming, type Size, type Stat, type Theme, type Tone } from "meh";

const asks = ui.button("Rename", "renames", { ask: { label: "Name" } });
const plain: Button = ui.button("Send", "sends", { about: 1 });
const [head, rows]: [string[], string[][]] = [["Page"], []];
const start = ui.text("Start");

ui.buttons(asks, plain, ui.link("More", "https://acme.dev"), ui.prompt("Investigate", "Check error", { source: "acme/api", primary: true }), ui.destination("Traces", { page: "traces", at: { id: 1 } }, { primary: false }), false);
ui.buttons([plain, false], ui.link("More", "https://acme.dev"));
ui.column([start, false], undefined, ui.quiet("more"));
const timing: RowTiming = { start_ms: 0, duration_ms: 42 };
const dest: PageDestination = { page: "traces", at: { id: "t1" } };
ui.rows([
  { title: "cart.ts", tone: "warn", timing, buttons: [plain, ui.button("Send", "sends"), ui.link("More", "https://acme.dev"), ui.prompt("Ask", "Look at cart.ts"), ui.destination("Open", dest)] },
  { title: "Go to traces", destination: dest },
], { total_ms: 100 });
// @ts-expect-error
ui.rows([{ title: "bad", open: { a: 1 }, destination: dest }]);
// @ts-expect-error
ui.rows([{ title: "bad", thread: "t1", destination: dest }]);
const stats: Stat[] = [{ label: "Errors", value: "142", detail: "+18%", tone: "bad" }];
const chart: Chart = { label: "Latency", labels: ["00:00", "01:00"], series: [{ label: "p95", values: [120, null], tone: "warn" }], markers: [{ at: 1, label: "v2", detail: "Deploy" }], unit: "ms" };
const tone: Tone = "good";
ui.stats(stats);
ui.chart(chart);
void tone;
// @ts-expect-error
ui.rows([{ title: "cart.ts", buttons: [asks] }]);

ui.table(head, rows);
ui.table(["Page", "Time"], rows);
ui.table(["1", "2", "3", "4", "5"], [["1", "2", "3", "4", "5"]]);
// @ts-expect-error
ui.table(["Page"], rows);
// @ts-expect-error
ui.table(["1", "2", "3", "4", "5", "6"], rows);

ui.under(null, ui.search({ label: "Find" }, ui.column(start)));
ui.updated(1700000000000, ui.under(null, start));
ui.under(null, ui.updated(1700000000000, start));
// @ts-expect-error
ui.column(ui.under(null, start));
// @ts-expect-error
ui.column(ui.search({ label: "Find" }, start));
// @ts-expect-error
ui.column(ui.updated(1700000000000, start));
// @ts-expect-error
extension({ settings: { render: () => ui.updated(1700000000000, start) } });

const ofAProject: Page = { render: async (project: Project, _at, options?: PageRenderOptions) => ui.updated(options?.reload ? 2 : 1, ui.text(`${(await project.threads()).length}`)) };
extension({ settings: { render: () => start }, page: ofAProject });
extension({ settings: { render: () => start }, page: { render: async (project) => ui.text(`${(await project.threads()).length}`) } });
extension({ page: { render: async (project) => ui.text(`${(await project.threads()).length}`) } });
export const onlySettings: Extension = extension({ settings: { render: () => start } });
export const onlyWidgets: Extension = extension({
  widgets: {
    get_issue: (step) => (step.status === "done" ? ui.column(ui.heading(step.tool), ui.text("ok")) : undefined),
  },
});
extension<Account>({ page: { render: async ({ account, get }) => ui.text(account.signed_in ? await get<string>("https://acme.dev/me") : "") } });
extension<Account>({ settings: { render: () => start }, page: { render: async (its) => ui.text(await its.get<string>("https://acme.dev/me", { pages: 1 })) } });
// @ts-expect-error
extension({ page: { render: async (its) => ui.text(await its.get<string>("https://acme.dev/me")) } });

const ofAnAccount: Page<number, AccountPage> = {
  render: async ({ account, cache }, days = 7) => ui.html({ data: { signed_in: account.signed_in, days, cached: (await cache.get<string>("k")) ?? null } }),
};
extension({ page: ofAnAccount });
extension({ page: ofAnAccount, pages: { project: ofAProject, account: ofAnAccount } });
extension({
  pages: {
    account: { render: async (its: AccountPage) => ui.html({ data: (await its.cache.get<string>("k")) ?? null }) },
    project: { render: async (project: Project) => ui.text(project.name) },
  },
});
extension<AccountPage | Project>({
  page: { render: () => withoutText },
  pages: { board: { render: (project) => ui.text("name" in project ? project.name : "") } },
});
// @ts-expect-error
extension({ pages: { project: { render: (_project: Project) => withoutText } } });
// @ts-expect-error
extension({ pages: { account: { render: (_its: AccountPage) => page } } });

export function mayAsk(ask?: Asks) {
  const button = ui.button("Rename", "renames", { ask });
  // @ts-expect-error
  ui.rows([{ title: "cart.ts", buttons: [button] }]);
  return ui.buttons(button);
}

interface Data { only: "running" | "all" }
const page = ui.html<Data>({ data: { only: "all" }, threads: [{ thread: "a" }, { thread: "b", parent: "a" }], text: "Two threads" });
const withoutText = ui.html<Data>({ data: { only: "all" } });
const withoutThreads = ui.html({ text: "Nothing yet" });
ui.under({ step: 1 }, page, { trail: [{ label: "All", open: null }] });
// @ts-expect-error
ui.html<Data>({ data: { only: "some" } });
// @ts-expect-error
ui.html<Data>({ threads: [{ thread: "a" }] });
// @ts-expect-error
ui.column(page);
// @ts-expect-error
ui.search({ label: "Find" }, page);

extension({ panel: { render: () => page }, page: { render: async () => ui.under(null, page) } });
extension({ panel: { render: async (_, at) => (at ? withoutThreads : start) } });
extension<Account>({ page: { render: () => withoutText } });
extension<Account>({ page: { render: async () => ui.under(null, withoutThreads) } });
// @ts-expect-error
extension({ panel: { render: () => withoutText } });
// @ts-expect-error
extension({ panel: { render: async () => ui.under(null, withoutText) } });
// @ts-expect-error
extension({ page: { render: () => withoutText } });
// @ts-expect-error
extension<Account>({ page: { render: () => page } });
// @ts-expect-error
extension<Account>({ page: { render: async () => ui.under(null, page) } });
// @ts-expect-error
extension({ settings: { render: () => withoutThreads } });

export async function inThePage(meh: Meh<Data>) {
  meh.on_render(({ data, threads, theme, platform, at }) => {
    const _theme: Theme = theme;
    const _platform: Platform = platform;
    const _at: import("meh").Json | undefined = at;
    void [_theme, _platform, _at];
    meh.set_state(theme === "dark" && data.only === "all" ? { at: threads?.items[0]?.thread } : undefined);
    meh.set_state(["a", "b"] as const);
  });
  await meh.open({ at: { only: "running" }, replace: true });
  await meh.open({ thread: "a" });
  await meh.open({ link: "https://acme.dev" });
  await meh.open({ prompt: "Fix the race" });
  await meh.open({ prompt: { text: "Fix the race", source: "sentry:acme/api" } });
  await meh.copy("hello");
  await meh.refresh();
  // @ts-expect-error
  await meh.open({ thread: "a", link: "https://acme.dev" });
  // @ts-expect-error
  await meh.open({ thread: "a", replace: true });
  const result = await meh.run_action("send", { about: 1, confirm: "Send it?" });
  if (result.status === "refused" || result.status === "unknown") return result.reason;
  const { groups } = await meh.thread_details("a");
  return groups.map(({ title, steps }) => `${title}: ${steps.length}`);
}

interface SavedPageState { at?: string }
export async function inTypedPage(meh: Meh<Data, SavedPageState, { only: "running" } | null>) {
  meh.on_render(({ at }) => {
    const _only: "running" | undefined = at?.only;
    void _only;
  });
  const _saved: string | undefined = meh.state?.at;
  void _saved;
  const target: OpenTarget<{ only: "running" } | null> = { at: { only: "running" }, replace: true };
  await meh.open(target);
  await meh.open({ at: null });
  meh.set_state({ at: "a" });
  // @ts-expect-error
  meh.set_state({ wrong: 1 });
}

interface At { file?: string }
const at: At = { file: "cart.ts" };
const only: string | undefined = ["high"][0];
export const chosen: Row[] = ["a"].map((id) => ({ title: id, open: only ? { only, id } : { id } }));
ui.rows([{ title: "cart.ts", open: at }, { title: "none", open: {} }]);
ui.rows(["a", "b"].map((id) => ({ title: id, open: { id, only }, buttons: [ui.button("Go", "goes", { about: ["a", "b"] as const })] })));
ui.rows([{ title: "nowhere" }, { title: "thread", thread: "t" }]);
ui.graph([{ title: "a", open: { only } }, { thread: "t", below: "a" }]);
ui.search({ label: "Find", open: only ? { only } : {} }, start);
ui.pick("Days", [{ label: "A week", value: { days: 7, only } }], { chosen: { days: 7, only } });
export const listed = <T>(rows: Row<T>[]) => ui.rows(rows);
export const drawn = <T>(boxes: Box<T>[]) => ui.graph(boxes);
// @ts-expect-error
ui.button("Go", "goes", { about: () => 1 });

export const saves = (thread: ClickedThread) => thread.save({ files: ["a", "b"] as const, only });

export type Importable = [import("meh").Plain, import("meh").RunState, import("meh").State, import("meh/test").MockThread];
export type DesignTokens = [Radius, Size, Motion, IconName];
const _radius: Radius = "--meh-radius-control";
const _size: Size = "--meh-control-height";
const _motion: Motion = "--meh-duration-quick";
const _icon: IconName = "copy";
const _facts = ui.facts({ Release: "0.4.2" }, { code: ["Release"] });
void [_radius, _size, _motion, _icon, _facts];
