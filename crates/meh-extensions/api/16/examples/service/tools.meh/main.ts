import {
  extension,
  ui,
  type Account,
  type Choice,
  type ClickedAccount,
  type Destination,
  type Page,
  type Refused,
  type Settings,
  type Typed,
} from "meh";

type Errors = { day: string; count: number }[];
type Project = { id: string; name: string };

const API = "https://acme.dev/api";

const page: Page<number, Account> = {
  async render({ account, get, sends_to }, days = 7) {
    if (!account.signed_in) return ui.nothing("Not signed in", "Sign in under Settings > Extensions.");
    const errors = await get<Errors>(`${API}/errors?user=${account.user_id}&days=${days}`);
    const trend = errors.map(({ day, count }) => ({ value: count, says: `${count} on ${day}` }));
    return ui.column(
      ui.pick("Days", [7, 30].map((it) => ({ label: `${it}`, value: it })), { chosen: days }),
      ui.rows([{ title: "Errors", detail: sends_to?.label, trend }]),
    );
  },
};

const said = (error: unknown) => {
  const { message, status, json } = error as Refused;
  return `${message.split("\n")[0]} (${status ?? "no answer"}, ${JSON.stringify(json ?? null)})`;
};

const settings: Settings<string> = {
  async render(its: Account, at) {
    if (!its.account.signed_in) return ui.quiet("Sign in to pick a project.");
    const teams = await its.get<Project[]>(`${API}/teams`).catch(said);
    if (typeof teams === "string") return ui.quiet(teams);
    const team = at ?? teams[0]?.id ?? "";
    const projects = await its.get<Project[]>(`${API}/teams/${team}/projects`);
    const choices = (all: Project[]): Choice<string>[] => all.map(({ id, name }) => ({ label: name, value: id }));
    return ui.column(
      ui.pick("Team", choices(teams), { chosen: team }),
      ui.pick("Send your threads to", choices(projects), { chosen: its.sends_to?.value, does: "send", none: "Off" }),
      ui.buttons(ui.button("New project", "create", { about: team, ask: { label: "Name", initial: "threads" } })),
    );
  },

  actions: {
    send(its: ClickedAccount, picked) {
      const choice = picked as Choice<string> | undefined;
      if (!choice) return its.send_threads_to(undefined);
      const to: Destination = { url: `${API}/projects/${choice.value}/keys`, pointer: "/0/dsn/public", ...choice };
      return its.send_threads_to(to);
    },
    async create(its, typed) {
      const { text, about } = typed as Typed<string>;
      if (!its.account.signed_in || its.sends_to?.label === text) throw new Error("You have that one already");
      const { id } = await its.post<Project>(`${API}/teams/${about}/projects`, { name: text }).catch((error) => {
        throw new Error(said(error));
      });
      await its.send_threads_to({ url: `${API}/projects/${id}/keys`, pointer: "/0/dsn/public", label: text, value: id });
    },
  },
};

export default extension({ page, settings });
