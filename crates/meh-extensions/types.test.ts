import { extension, ui, type Account, type Asks, type Box, type Button, type ClickedThread, type Extension, type Page, type Project, type Row } from "meh";

const asks = ui.button("Rename", "renames", { ask: { label: "Name" } });
const plain: Button = ui.button("Send", "sends", { about: 1 });
const [head, rows]: [string[], string[][]] = [["Page"], []];
const start = ui.text("Start");

ui.buttons(asks, plain, ui.link("More", "https://acme.dev"), false);
ui.rows([{ title: "cart.ts", buttons: [plain, ui.button("Send", "sends"), ui.link("More", "https://acme.dev")] }]);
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
// @ts-expect-error
ui.column(ui.under(null, start));
// @ts-expect-error
ui.column(ui.search({ label: "Find" }, start));

const ofAProject: Page = { render: async (project: Project) => ui.text(`${(await project.threads()).length}`) };
extension({ settings: { render: () => start }, page: ofAProject });
extension({ settings: { render: () => start }, page: { render: async (project) => ui.text(`${(await project.threads()).length}`) } });
extension({ page: { render: async (project) => ui.text(`${(await project.threads()).length}`) } });
export const onlySettings: Extension = extension({ settings: { render: () => start } });
extension<Account>({ page: { render: async ({ account, get }) => ui.text(account.signed_in ? await get<string>("https://acme.dev/me") : "") } });
extension<Account>({ settings: { render: () => start }, page: { render: async (its) => ui.text(await its.get<string>("https://acme.dev/me")) } });
// @ts-expect-error
extension({ page: { render: async (its) => ui.text(await its.get<string>("https://acme.dev/me")) } });

export function mayAsk(ask?: Asks) {
  const button = ui.button("Rename", "renames", { ask });
  // @ts-expect-error
  ui.rows([{ title: "cart.ts", buttons: [button] }]);
  return ui.buttons(button);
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
