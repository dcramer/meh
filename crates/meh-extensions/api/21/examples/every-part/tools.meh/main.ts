import {
  extension,
  ui,
  visible,
  type Asks,
  type Box,
  type Button,
  type Change,
  type Chart,
  type Choice,
  type ClickedThread,
  type Entry,
  type Extension,
  type File,
  type Glance,
  type Icon,
  type Json,
  type Listed,
  type Page,
  type PageDestination,
  type Panel,
  type PanelThread,
  type Point,
  type Project,
  type PullRequest,
  type Row,
  type RowTiming,
  type Search,
  type Share,
  type Stat,
  type State,
  type Step,
  type Thread,
  type Tone,
  type Typed,
  type View,
} from "meh";

type At = { at: "words" | "lists" | "knows" | "nothing" | "html"; typed?: string } | { file: string; line?: number } | { diff: string };

const ICONS: Icon[] = ["folder", "file", "passed", "failed", "running", "skipped", "person"];
const STATES: Record<State, string> = {
  needs_you: "Needs you",
  failed: "Failed",
  unread: "Unread",
  working: "Working",
  later: "Later",
  quiet: "Quiet",
};
const about = (its: PullRequest | undefined) => (its ? `#${its.number} ${its.state} ${its.url}` : "None");
const total = (all: Change[]) => all.reduce((sum, { added, removed }) => sum + added + removed, 0);
const said = (file: File) => ("text" in file ? file.text : "too_big" in file ? "It's too big" : "It isn't text");
const start: Step = { label: "Start", open: null };

const words = (typed = ""): View => {
  const search: Search = { label: "Find a word", typed, open: { at: "words" } };
  const name: Asks = { label: "Name", initial: "cart" };
  const buttons: Button[] = [
    ui.button("Send it", "sends", { about: "cart.ts", primary: true, confirm: "Send it now?" }),
    ui.button("Rename it", "renames", { about: "cart.ts", ask: name }),
    ui.button("Remove it", "sends", { about: "cart.ts", danger: true, quiet: true }),
    ui.link("Read more", "https://acme.dev/more"),
    ui.copy("Copy link", "https://acme.dev/more"),
    ui.prompt("Investigate", "Look into cart.ts latency", { source: "acme/shop", primary: false }),
  ];
  const choices: Choice<number>[] = [
    { label: "A week", value: 7 },
    { label: "A month", value: 30 },
  ];
  return ui.search(
    search,
    ui.under(
      null,
      ui.column(
        ui.heading("Words"),
        ui.text("Plain words"),
        typed !== "" && ui.quiet(`Looking for ${typed}`),
        ui.markdown("**Bold** <!-- unseen --> words"),
        ui.text(visible("Only <b>what's</b> shown")),
        ui.status("Public · v2", { tone: "good", detail: "Expires Jan 30, 2027" }),
        ui.notice("v3 ready · published link is v2", { tone: "warn", title: "Outdated" }),
        ui.copy_field("https://acme.dev/s/abc", { label: "Link", open: "https://acme.dev/s/abc", primary: true }),
        ui.facts({ Branch: "main", Tests: "12" }, { code: ["Branch"] }),
        ui.pick("Days", choices, { chosen: 7 }),
        ui.pick("Keep for", choices, { does: "picks", none: "Off", create: { label: "New one", value: 0 }, detail: "For how long" }),
        ui.buttons(...buttons, false),
      ),
      { trail: [start, { label: "Words" }] },
    ),
  );
};

const lists = (): View => {
  const trend: Point[] = [
    { value: 1.5, says: "1.5 s" },
    { value: null, says: "Nothing" },
  ];
  const shares: Share[] = [
    { label: "Commands", value: 3, says: "3 h" },
    { label: "Thinking", value: 1.5, says: "1.5 h" },
  ];
  const stats: Stat[] = [
    { label: "Errors", value: "14", detail: "+2 today", tone: "bad" },
    { label: "Latency", value: "48 ms", detail: "p95", tone: "good" },
  ];
  const chart: Chart = {
    label: "Latency",
    labels: ["00:00", "01:00", "02:00"],
    series: [{ label: "p95", values: [42, null, 68], tone: "warn" }],
    markers: [{ at: 2, label: "v2.1", detail: "Deploy" }],
    unit: "ms",
  };
  const tone: Tone = "warn";
  const timing: RowTiming = { start_ms: 10, duration_ms: 120 };
  const rows: Row<At>[] = [
    ...ICONS.map((icon) => ({ title: icon, icon })),
    {
      title: "cart.ts",
      tone,
      mono: true,
      detail: "edited",
      counts: [3, 1],
      body: "Two of its lines are long",
      indent: 1,
      trend,
      says: "$12",
      timing,
      buttons: [ui.button("Send it", "sends", { about: "cart.ts" })],
      open: { file: "src/cart.ts", line: 2 },
    },
    { title: "A thread elsewhere", thread: "t_1" },
  ];
  const boxes: Box<At>[] = [
    { id: "docs", title: "Docs", detail: "3 pages", open: { at: "words" } },
    { id: "api", title: "API", below: "docs" },
    { thread: "00000000010000000000000001", detail: "On its own", below: "docs" },
  ];
  return ui.under(
    { at: "words" },
    ui.column(
      ui.rows(rows, { find: "Filter", total_ms: 500 }),
      ui.stats(stats),
      ui.chart(chart),
      ui.meter("Covered", 81.4),
      ui.shares(shares),
      ui.table(["Page", "Time"], [["/", "1.2 s"], ["/cart", "0.4 s"]]),
      ui.graph(boxes),
    ),
  );
};

const knows = async (thread: PanelThread): Promise<View> => {
  const [branch, entries, found, below] = await Promise.all([thread.branch(), thread.list("src"), thread.search("cart"), thread.subthreads()]);
  const names = (entries ?? []).map(({ name, folder }: Entry) => (folder ? `${name}/` : name));
  const isAFile = (await thread.list("src/cart.ts")) === null;
  const wrong = await thread.read("gone.ts").then(said, () => "It isn't there");
  return ui.facts({
    ID: thread.id,
    Title: thread.title,
    Project: thread.project,
    Chat: `${thread.is_chat}`,
    "Pull request": about(thread.pull_request),
    GitHub: thread.github?.repository ?? "None",
    Saved: JSON.stringify(thread.saved ?? null),
    "For the project": JSON.stringify(thread.saved_for_project ?? null),
    Branch: branch ?? "None",
    "In src": names.sort().join(", "),
    "Is a file": `${isAFile}`,
    Found: found.join(", "),
    Below: below.map(({ title, state, parent }: Listed) => `${title}: ${STATES[state]}, ${parent === thread.id}`).join(", "),
    Big: said(await thread.read("big.log")),
    Picture: said(await thread.read("logo.png")),
    Gone: wrong,
  });
};

export type Data = { title: string };

const html = async (thread: PanelThread) =>
  ui.html<Data>({
    data: { title: thread.title },
    threads: [{ thread: thread.id }, ...(await thread.subthreads()).map(({ id, parent }) => ({ thread: id, parent }))],
    text: `${thread.title}, with its subthreads`,
  });

const show = async (thread: Thread, path: string, line?: number) => {
  const file = await thread.read(path);
  return "text" in file ? ui.code(path, file.text, { line, saves: true }) : ui.file(path);
};

const panel: Panel<At> = {
  async glance(thread): Promise<Glance | undefined> {
    const changes = await thread.changes();
    const [added, removed] = [changes.reduce((sum, its) => sum + its.added, 0), changes.reduce((sum, its) => sum + its.removed, 0)];
    return changes.length ? { says: "Changed", more: `${changes.length} files`, counts: [added, removed], badge: changes.length, failed: total(changes) > 100 } : undefined;
  },

  async render(thread, at) {
    if (!at) {
      const all = await thread.changes();
      if (!all.length) return ui.nothing("Nothing changed", "It shows what a thread did.");
      return ui.rows<At>([
        { title: "Words", open: { at: "words" } },
        { title: "Lists", open: { at: "lists" } },
        { title: "What it knows", open: { at: "knows" } },
        { title: "HTML", open: { at: "html" } },
        ...all.map(({ path }) => ({ title: path, open: { diff: path } })),
      ]);
    }
    if ("at" in at && at.at === "nothing") return ui.nothing("Nothing here");
    if ("file" in at) return show(thread, at.file, at.line);
    if ("diff" in at) return ui.diff(at.diff, await thread.diff(at.diff));
    if (at.at === "html") return ui.under(null, await html(thread));
    return at.at === "words" ? words(at.typed) : at.at === "lists" ? lists() : knows(thread);
  },

  actions: {
    sends: (thread, about) => thread.send(`Look at ${about as string}`),
    async renames(thread: ClickedThread, its) {
      const { text, about } = its as Typed<string>;
      await thread.save({ [about ?? ""]: text });
      await thread.save_for_project({ last: text });
    },
    async picks(thread, picked) {
      const choice = picked as Choice<number> | undefined;
      if (!choice) return thread.save(undefined);
      await thread.start({ title: choice.label, text: `Keep it for ${choice.value} days`, save: choice.value });
    },
    fails() {
      throw new Error("There's nothing to do");
    },
  },
};

const page: Page<Json> = {
  async render(project: Project, at, options) {
    const threads = await project.threads();
    if (at) return ui.under(null, ui.text(`${project.name} ${typeof project.id}: ${JSON.stringify(at)}`));
    const board: PageDestination = { page: "board", at: { from: "page", reload: Boolean(options?.reload) } };
    return ui.updated(
      1700000000000,
      ui.column(
        ui.rows([
          ...threads.map(({ title, state }) => ({ title, detail: STATES[state], open: { title } })),
          { title: "Open board", destination: board },
        ]),
        ui.graph(threads.map(({ id, parent }) => ({ thread: id, below: parent }))),
        ui.buttons(ui.link("Read more", "https://acme.dev/more"), ui.destination("Board", board)),
      ),
    );
  },
};

const board: Page<Json> = {
  render(project: Project) {
    return ui.text(`Board: ${project.name}`);
  },
};

const all: Extension = { panel, page, pages: { board } };

export default extension(all);
