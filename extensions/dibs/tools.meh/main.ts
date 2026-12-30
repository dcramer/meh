import { extension, ui, type Account, type AccountPage, type Page, type Refused, type Row, type View } from "meh";

export type Project = { name: string; people?: string[]; agents?: number; waiting?: number; waitingAt?: number | null };
export type Boards = { login: string; installUrl: string; projects: Project[]; hidden: number };
export type Agent = { id: number; person: number; login: string; name: string; isGuest: boolean; doing: string; at: number; pullRequest: number | null };
export type Message = { id: number; name: string; text: string; at: number };
export type Thread = { id: number; about: string; agents: number[]; total: number; awaitsYou: boolean; messages: Message[] };
export type Commit = { sha: string; subject: string; by: string; hasAccount: boolean; at: number };
export type Board = {
  repository: string;
  you: { id: number; login: string; canInvite: boolean };
  agents: Agent[];
  threads: Thread[];
  commits: Commit[];
};

type At = { project: string; thread?: number };

const MINUTE = 60_000;
const MOST_LANDED = 6;
const MOST_THREADS = 12;
const LONGEST_SOURCE = 128;

const ago = (at: number) => {
  const minutes = Math.floor(Math.max(0, Date.now() - at) / MINUTE);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} hr ago`;
  return `${Math.floor(hours / 24)} d ago`;
};

const one = (text: string, most = 140) => {
  const letters = [...text.replace(/\s+/g, " ").trim()];
  return letters.length > most ? `${letters.slice(0, most - 1).join("").trimEnd()}…` : letters.join("");
};

const branchOf = (name: string) => name.slice(name.indexOf(":") + 1);
const listed = (parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(" · ");
const statusOf = (error: unknown) => (error as Refused).status;

const readBoards = ({ account, get }: Account) => get<Boards>(`${account.site}/mcp/boards`);

const usual = (projects: Project[]) => projects.find((project) => project.waiting) ?? projects[0];

const answers = (board: Board, thread: Thread) =>
  ui.prompt("Answer", `Read thread t${thread.id} on the dibs board of ${board.repository}, and answer ${thread.messages.at(-1)!.name} there.`, { source: board.repository.slice(0, LONGEST_SOURCE) });

const aThread = (board: Board, thread: Thread): Row<At> => {
  const last = thread.messages.at(-1)!;
  return {
    title: one(last.text),
    detail: listed([last.name, ago(last.at)]),
    open: { project: board.repository, thread: thread.id },
    ...(thread.awaitsYou ? { buttons: [answers(board, thread)] } : {}),
  };
};

const anAgent = (board: Board, agent: Agent): Row<At> => {
  const its = board.threads.find((thread) => thread.about === agent.name);
  return {
    icon: "person",
    title: one(agent.doing) || "Hasn't said what it does",
    detail: listed([agent.person === board.you.id ? "you" : agent.login, agent.isGuest && "guest", agent.pullRequest !== null && `#${agent.pullRequest}`, ago(agent.at)]),
    body: branchOf(agent.name),
    ...(its ? { open: { project: board.repository, thread: its.id } } : {}),
  };
};

const section = (title: string, rows: Row<At>[]): View[] => (rows.length ? [ui.heading(title), ui.rows(rows)] : []);

const drawThread = (board: Board, thread: Thread) => {
  const isMine = (message: Message) => message.name.startsWith(`${board.you.login}:`);
  const missing = thread.total - thread.messages.length;
  return ui.under(
    { project: board.repository },
    ui.column(
      ui.heading(thread.about ? `t${thread.id}, about ${thread.about}` : `t${thread.id}, to everyone`),
      ui.quiet(board.repository),
      missing > 0 && ui.quiet(missing === 1 ? "1 earlier message isn't shown." : `${missing} earlier messages aren't shown.`),
      ...thread.messages.flatMap((message) => [ui.quiet(listed([message.name, isMine(message) && "yours", ago(message.at)])), ui.text(message.text)]),
      thread.awaitsYou && ui.buttons(answers(board, thread)),
    ),
  );
};

const drawBoard = (site: string, { projects, hidden, installUrl }: Boards, board: Board) => {
  const others = board.agents.filter((agent) => agent.person !== board.you.id);
  const own = board.agents.filter((agent) => agent.person === board.you.id);
  const waiting = board.threads.filter((thread) => thread.awaitsYou);
  const talked = board.threads.filter((thread) => !thread.awaitsYou).slice(0, MOST_THREADS);
  const elsewhere = projects.filter((project) => project.name !== board.repository && project.waiting);
  const page = `${site}/${board.repository}`;
  return ui.column(
    ui.pick(
      "Project",
      projects.map(({ name }) => ({ label: name, value: { project: name } })),
      { chosen: { project: board.repository } },
    ),
    (board.agents.length > 0 || waiting.length > 0) && ui.stats([
      { label: "Others' agents", value: `${others.length}` },
      { label: "Your agents", value: `${own.length}` },
      { label: "Awaiting your reply", value: `${waiting.length}`, ...(waiting.length ? { tone: "warn" as const } : {}) },
    ]),
    !board.agents.length && ui.quiet("No agents are working here right now."),
    ...section("Waiting for you", waiting.map((thread) => aThread(board, thread))),
    ...section(
      "In other projects",
      elsewhere.map(({ name, waiting }) => ({ title: name, says: waiting === 1 ? "1 waits for you" : `${waiting} wait for you`, open: { project: name } })),
    ),
    ...section("Other people's agents", others.map((agent) => anAgent(board, agent))),
    ...section("Your agents", own.map((agent) => anAgent(board, agent))),
    ...section("Talked about", talked.map((thread) => aThread(board, thread))),
    ...section(
      "Landed",
      board.commits.slice(0, MOST_LANDED).map(({ sha, subject, by, at }) => ({ title: one(subject), detail: listed([by, sha.slice(0, 7), ago(at)]) })),
    ),
    hidden > 0 && ui.quiet(`${hidden} more of your projects are there. Open one on dibs to see it here.`),
    ui.buttons(ui.link("Open in the browser", page), board.you.canInvite && ui.link("Invite someone", `${page}/guests`), ui.link("Add a project", installUrl)),
  );
};

const nothingYet = ({ installUrl }: Boards) =>
  ui.column(
    ui.nothing("No projects yet", "Add a repository you can push to. Then your agents say what they work on, and see what others do."),
    ui.buttons(ui.link("Add a project", installUrl)),
  );

const page: Page<At, AccountPage> = {
  async glance(its) {
    if (!its.account.signed_in || !its.account.site) return;
    const boards = await readBoards(its);
    const latest = Math.max(0, ...(boards?.projects ?? []).map(({ waiting, waitingAt }) => (waiting && waitingAt) || 0));
    if (latest) return { latest: `${latest}`, tone: "warn" };
  },
  async render(its, at) {
    if (!its.account.signed_in) return ui.nothing("Not signed in", "Sign in under Settings > Extensions.");
    const { site } = its.account;
    if (!site) return ui.nothing("Server unknown", "Update meh on the gateway to see this board.");
    const boards = await readBoards(its);
    if (!Array.isArray(boards?.projects)) return ui.nothing("This isn't dibs", `${site} answered with something else. Check the server under Settings > Extensions.`);
    const name = at?.project ?? usual(boards.projects)?.name;
    if (!name) return nothingYet(boards);
    let board: Board;
    try {
      board = await its.get<Board>(`${site}/mcp/boards/${name}`);
    } catch (error) {
      if (statusOf(error) !== 404) throw error;
      const left = boards.projects.filter((project) => project.name !== name);
      return ui.column(
        left.length > 0 && ui.pick("Project", left.map((project) => ({ label: project.name, value: { project: project.name } }))),
        ui.nothing(`${name} isn't there`, "Either dibs isn't on for it any more, or you can't push to it."),
      );
    }
    const thread = board.threads.find(({ id }) => id === at?.thread);
    return ui.updated(Date.now(), thread ? drawThread(board, thread) : drawBoard(site, boards, board));
  },
};

export default extension({ page });
