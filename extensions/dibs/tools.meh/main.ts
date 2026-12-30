import { extension, ui, type Json, type Row, type View } from "meh";

export type Agent = { name: string; login: string; isYou: boolean; isGuest: boolean; doing: string; at: number; pullRequest: number | null };
export type Message = { name: string; text: string; at: number };
export type Thread = { id: number; about: string; awaitsYou: boolean; yourBranches: string[]; total: number; messages: Message[] };
export type Commit = { sha: string; subject: string; by: string; at: number };
export type Board = { repository: string; url: string; you: string; agents: Agent[]; threads: Thread[]; commits: Commit[] };
export type Refusal = { refused: string; repository: string; installUrl: string };

type At = { thread: number };
type Asked = { thread: number; repository: string };
type Here = { repository: string; branch: string | null };

const MINUTE = 60_000;
const MOST_TALKED = 6;
const NOT_THERE = /not found|unknown|-3200[12]|-32601/i;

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

const loginOf = (name: string) => name.split(":", 1)[0]!;
const listed = (parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(", ");
const section = (title: string, rows: Row<At>[]): View[] => (rows.length ? [ui.heading(title), ui.rows(rows)] : []);

const whom = (board: Board, thread: Thread) => {
  if (!thread.about) return "to everyone";
  const login = loginOf(thread.about);
  return login === board.you ? "to you" : `to ${login}`;
};

const answer = (here: Here, thread: Thread) => {
  const about: Asked = { thread: thread.id, repository: here.repository };
  return ui.buttons(ui.button("Let my agent answer", "answer", { about, primary: true }));
};

const asked = (here: Here, title: string, threads: Thread[]): View[] => {
  if (!threads.length) return [];
  const each = threads.flatMap((thread) => {
    const last = thread.messages.at(-1)!;
    return [ui.text(last.text), ui.quiet(listed([loginOf(last.name), ago(last.at)])), answer(here, thread)];
  });
  return [ui.heading(title), ...each];
};

const isForOthers = (thread: Thread, { branch }: Here) => thread.yourBranches.length > 0 && (branch === null || !thread.yourBranches.includes(branch));

const drawThread = (board: Board, thread: Thread, here: Here) => {
  const missing = thread.total - thread.messages.length;
  return ui.under(
    null,
    ui.column(
      ui.heading(`${loginOf(thread.messages[0]!.name)} ${whom(board, thread)}`),
      missing > 0 && ui.quiet(missing === 1 ? "1 earlier message isn't shown." : `${missing} earlier messages aren't shown.`),
      ...thread.messages.flatMap(({ name, text, at }) => [ui.quiet(listed([loginOf(name), ago(at)])), ui.text(text)]),
      thread.awaitsYou && !isForOthers(thread, here) && answer(here, thread),
    ),
  );
};

const drawBoard = (board: Board, here: Here) => {
  const threads = board.threads.filter((thread) => thread.messages.length > 0);
  const waiting = threads.filter((thread) => thread.awaitsYou);
  const talked = threads.filter((thread) => !thread.awaitsYou).slice(0, MOST_TALKED);
  return ui.column(
    ui.rows([{ icon: "project", title: board.repository, buttons: [ui.link("Open", board.url)] }]),
    ...asked(here, "Asked of this agent", waiting.filter((thread) => thread.yourBranches.length > 0 && !isForOthers(thread, here))),
    ...asked(here, "Asked of you", waiting.filter((thread) => !thread.yourBranches.length)),
    ...section(
      "Asked of your other agents",
      waiting
        .filter((thread) => isForOthers(thread, here))
        .map((thread) => aThread(board, thread)),
    ),
    ...section(
      "Working now",
      board.agents.map(({ login, isYou, isGuest, doing, at, pullRequest }) => ({
        title: one(doing) || "Hasn't said what it does",
        detail: listed([isYou ? "you" : login, isGuest && "guest", pullRequest !== null && `#${pullRequest}`, ago(at)]),
      })),
    ),
    !board.agents.length && ui.quiet("No agents are working here right now."),
    ...section("Talked about", talked.map((thread) => aThread(board, thread))),
    ...section("Landed", board.commits.map(({ subject, by, at }) => ({ title: one(subject), detail: listed([by, ago(at)]) }))),
  );
};

const aThread = (board: Board, thread: Thread): Row<At> => {
  const last = thread.messages.at(-1)!;
  return { title: one(last.text), detail: listed([`${loginOf(last.name)} ${whom(board, thread)}`, ago(last.at)]), open: { thread: thread.id } };
};

const drawRefusal = ({ refused, repository, installUrl }: Refusal) => {
  if (refused === "too_often") return ui.nothing("Too many looks at once", "Wait a minute, then open this again.");
  if (refused === "not_accepted") return ui.nothing("You're invited to this board", `Open ${repository} on dibs in your browser and choose Join.`);
  if (refused !== "not_installed") return ui.nothing("GitHub doesn't answer", "dibs asks GitHub who may see a project. Open this again in a minute.");
  return ui.column(
    ui.nothing(`${repository} isn't on dibs`, "Or you can't push to it on GitHub. An admin of the project can add it. In a fork, the board is at the original project."),
    ui.buttons(ui.link("Add a project", installUrl)),
  );
};

const isBoard = (data: Json): data is Json & Board => {
  const its = data as Partial<Board> | null;
  return Array.isArray(its?.agents) && Array.isArray(its?.threads) && Array.isArray(its?.commits);
};

export default extension({
  panel: {
    async render(thread, at?: Json) {
      const board = thread.resources?.board;
      if (board?.data === undefined) {
        const why = board?.failed ?? "Update meh on the gateway to see it.";
        return NOT_THERE.test(why) ? ui.nothing("Your dibs server is too old", "Update it to see its board here. Your agents can still use it.") : ui.nothing("Can't show the board", why);
      }
      if ((board.data as Refusal | null)?.refused) return drawRefusal(board.data as Refusal);
      if (!isBoard(board.data)) return ui.nothing("This isn't dibs", "The server answered with something else. Check it under Settings > Extensions.");
      const its: Board = board.data;
      const opened = its.threads.find(({ id, messages }) => id === (at as At | null | undefined)?.thread && messages.length > 0);
      const isWaiting = its.threads.some((talk) => talk.awaitsYou && talk.yourBranches.length > 0);
      const here = { repository: thread.github?.repository ?? "", branch: isWaiting ? await thread.branch().catch(() => null) : null };
      return opened ? drawThread(its, opened, here) : drawBoard(its, here);
    },
    actions: {
      answer(thread, about) {
        const { thread: id, repository } = (about ?? {}) as Asked;
        if (!Number.isSafeInteger(id) || !repository || repository !== thread.github?.repository) throw new Error("That question isn't there any more");
        return thread.send(`Read thread t${id} on the dibs board of ${repository}, and answer it there.`);
      },
    },
  },
});
