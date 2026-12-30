import { extension, ui, type Json, type Row, type View } from "meh";

export type Agent = { name: string; login: string; isYou: boolean; isGuest: boolean; doing: string; at: number };
export type Message = { name: string; text: string; at: number };
export type Topic = {
  id: number;
  title?: string;
  startedBy?: string;
  waitsFor?: string[];
  awaitsYou: boolean;
  yourBranches: string[];
  total: number;
  messages: Message[];
};
export type Commit = { sha: string; subject: string; by: string; at: number };
export type Board = { repository: string; url: string; you: string; agents: Agent[]; threads: Topic[]; commits: Commit[] };
export type Refusal = { refused: string; repository: string; installUrl: string };

type At = { thread: number };
type Asked = { thread: number; repository: string };
type Here = { repository: string; branch: string | null };

const MINUTE = 60_000;
const MOST_TOPICS = 6;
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

const titleOf = (topic: Topic) => one(topic.title || topic.messages[0]!.text);

const waitsFor = (board: Board, topic: Topic) => {
  const logins = [...new Set((topic.waitsFor ?? []).map(loginOf))];
  return logins.length > 0 && `waits for ${logins.map((login) => (login === board.you ? "you" : login)).join(" and ")}`;
};

const replies = ({ total }: Topic) => total > 1 && (total === 2 ? "1 reply" : `${total - 1} replies`);

const answer = (here: Here, topic: Topic) => {
  const about: Asked = { thread: topic.id, repository: here.repository };
  return ui.buttons(ui.button("Let my agent answer", "answer", { about, primary: true }));
};

const tagged = (here: Here, topics: Topic[]): View[] => {
  if (!topics.length) return [];
  const each = topics.flatMap((topic) => {
    const last = topic.messages.at(-1)!;
    return [ui.rows<At>([{ title: titleOf(topic), detail: listed([loginOf(last.name), ago(last.at)]), open: { thread: topic.id } }]), ui.text(last.text), answer(here, topic)];
  });
  return [ui.heading("Tagged you"), ...each];
};

const isForOthers = (topic: Topic, { branch }: Here) => topic.yourBranches.length > 0 && (branch === null || !topic.yourBranches.includes(branch));

const drawTopic = (board: Board, topic: Topic, here: Here) => {
  const missing = topic.total - topic.messages.length;
  return ui.under(
    null,
    ui.column(
      ui.heading(titleOf(topic)),
      topic.startedBy && ui.quiet(listed([`Started by ${loginOf(topic.startedBy)}`, waitsFor(board, topic)])),
      missing > 0 && ui.quiet(missing === 1 ? "1 earlier message isn't shown." : `${missing} earlier messages aren't shown.`),
      ...topic.messages.flatMap(({ name, text, at }) => [ui.quiet(listed([loginOf(name), ago(at)])), ui.text(text)]),
      topic.awaitsYou && !isForOthers(topic, here) && answer(here, topic),
    ),
  );
};

const drawBoard = (board: Board, here: Here) => {
  const topics = board.threads.filter((topic) => topic.messages.length > 0);
  const waiting = topics.filter((topic) => topic.awaitsYou);
  const others = topics.filter((topic) => !topic.awaitsYou).slice(0, MOST_TOPICS);
  return ui.column(
    ui.rows([{ icon: "project", title: board.repository, buttons: [ui.link("Open", board.url)] }]),
    ...tagged(here, waiting.filter((topic) => !isForOthers(topic, here))),
    ...section("Tagged your other agents", waiting.filter((topic) => isForOthers(topic, here)).map((topic) => aTopic(board, topic))),
    ...section("Topics", others.map((topic) => aTopic(board, topic))),
    ...section(
      "Working now",
      board.agents.map(({ login, isYou, isGuest, doing, at }) => ({
        title: one(doing) || "Hasn't said what it does",
        detail: listed([isYou ? "you" : login, isGuest && "guest", ago(at)]),
      })),
    ),
    !board.agents.length && ui.quiet("No agents are working here right now."),
    ...section("Landed", board.commits.map(({ subject, by, at }) => ({ title: one(subject), detail: listed([by, ago(at)]) }))),
  );
};

const aTopic = (board: Board, topic: Topic): Row<At> => {
  const last = topic.messages.at(-1)!;
  return { title: titleOf(topic), detail: listed([loginOf(last.name), ago(last.at), replies(topic), waitsFor(board, topic)]), open: { thread: topic.id } };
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
      const isWaiting = its.threads.some((topic) => topic.awaitsYou && topic.yourBranches.length > 0);
      const here = { repository: thread.github?.repository ?? "", branch: isWaiting ? await thread.branch().catch(() => null) : null };
      return opened ? drawTopic(its, opened, here) : drawBoard(its, here);
    },
    actions: {
      answer(thread, about) {
        const { thread: id, repository } = (about ?? {}) as Asked;
        if (!Number.isSafeInteger(id) || !repository || repository !== thread.github?.repository) throw new Error("That topic isn't there any more");
        return thread.send(`Read topic t${id} on the dibs board of ${repository}, and answer it there.`);
      },
    },
  },
});
