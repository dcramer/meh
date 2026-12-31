import { extension, ui, type Json, type Row, type View } from "meh";

export type Agent = { name: string; login: string; topic?: string; isYou: boolean; isGuest: boolean; doing: string; at: number };
export type Message = { name: string; text: string; at: number };
export type Topic = {
  id: number;
  title?: string;
  waitsFor?: string[];
  awaitsYou: boolean;
  asked?: Message;
  yourBranches: string[];
  total: number;
  messages: Message[];
};
export type Commit = { sha: string; subject: string; by: string; at: number };
export type Board = { repository: string; url: string; you: string; agents: Agent[]; threads: Topic[]; commits: Commit[] };
export type Refusal = { refused: string; repository: string; installUrl: string };

type At = { thread: number } | { agent: string };
type Asked = { thread: number; repository: string };
type Here = { repository: string; branch: string | null };

const MINUTE = 60_000;
const MOST_TOPICS = 6;
const MOST_WITH_TEXT = 3;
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
const who = (board: Board, name: string) => (loginOf(name) === board.you ? "you" : loginOf(name));
const listed = (parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(", ");
const section = (title: string, rows: Row<At>[]): View[] => (rows.length ? [ui.heading(title), ui.rows(rows)] : []);

const titleOf = (topic: Topic) => one(topic.title || topic.messages[0]!.text);

const waitsFor = (board: Board, topic: Topic) => {
  const people = [...new Set((topic.waitsFor ?? []).map((name) => who(board, name)))];
  return people.length > 0 && `waits for ${people.join(" and ")}`;
};

const replies = ({ total }: Topic) => total > 1 && (total === 2 ? "1 reply" : `${total - 1} replies`);

const answer = (here: Here, topic: Topic) => {
  const about: Asked = { thread: topic.id, repository: here.repository };
  return ui.button("Let my agent answer", "answer", { about, primary: true });
};

const tagged = (board: Board, here: Here, topics: Topic[]): View[] => {
  if (!topics.length) return [];
  const each = topics.slice(0, MOST_WITH_TEXT).flatMap((topic) => {
    const { name, text, at } = topic.asked ?? topic.messages.at(-1)!;
    const body = text === titleOf(topic) ? undefined : text;
    return [ui.rows<At>([{ title: titleOf(topic), detail: listed([who(board, name), ago(at)]), body, open: { thread: topic.id } }]), ui.buttons(answer(here, topic))];
  });
  const more = topics.slice(MOST_WITH_TEXT).map((topic) => aTopic(board, topic));
  return [ui.heading("Tagged you"), ...each, ...(more.length ? [ui.rows(more)] : [])];
};

const isForOthers = (topic: Topic, { branch }: Here) => topic.yourBranches.length > 0 && (branch === null || !topic.yourBranches.includes(branch));

const drawTopic = (board: Board, topic: Topic, here: Here) => {
  const missing = topic.total - topic.messages.length;
  const waits = waitsFor(board, topic);
  return ui.under(
    null,
    ui.column(
      ui.text(titleOf(topic)),
      topic.awaitsYou ? ui.quiet("Waits for you") : waits && ui.quiet(waits.replace(/^w/, "W")),
      missing > 0 && ui.quiet(missing === 1 ? "1 earlier message isn't shown." : `${missing} earlier messages aren't shown.`),
      ui.rows(topic.messages.map(({ name, text, at }) => ({ title: who(board, name), detail: ago(at), body: text }))),
      ui.buttons(topic.awaitsYou && !isForOthers(topic, here) && answer(here, topic), ui.link("Open in browser", `${board.url}#t${topic.id}`)),
    ),
  );
};

const drawAgent = (board: Board, { name, topic, isGuest, doing, at }: Agent) => {
  const topics = board.threads.filter((topic) => topic.messages.some((message) => message.name === name) || topic.waitsFor?.some((one) => one === name || one === loginOf(name)));
  return ui.under(
    null,
    ui.column(
      ui.text(doing || "Hasn't said what it does"),
      ui.quiet(listed([who(board, name), isGuest && "guest", topic ? `#${topic}` : name.slice(name.indexOf(":") + 1), ago(at)])),
      ...section("Channels", topics.map((topic) => aTopic(board, topic))),
    ),
  );
};

const drawBoard = (board: Board, here: Here) => {
  const topics = board.threads.filter((topic) => topic.messages.length > 0);
  const waiting = topics.filter((topic) => topic.awaitsYou);
  const others = topics.filter((topic) => !topic.awaitsYou).slice(0, MOST_TOPICS);
  return ui.column(
    ui.rows([{ icon: "project", title: board.repository, buttons: [ui.link("Open", board.url)] }]),
    ...tagged(board, here, waiting.filter((topic) => !isForOthers(topic, here))),
    ...section("Tagged your other agents", waiting.filter((topic) => isForOthers(topic, here)).map((topic) => aTopic(board, topic))),
    ...section("Channels", others.map((topic) => aTopic(board, topic))),
    ...section(
      "Working now",
      board.agents.map(({ name, isGuest, doing, at }) => ({
        title: one(doing) || "Hasn't said what it does",
        detail: listed([who(board, name), isGuest && "guest", ago(at)]),
        open: { agent: name },
      })),
    ),
    !board.agents.length && ui.quiet("No agents are working here right now."),
    ...section("Landed", board.commits.map(({ subject, by, at }) => ({ title: one(subject), detail: listed([by, ago(at)]) }))),
  );
};

const aTopic = (board: Board, topic: Topic): Row<At> => {
  const last = topic.messages.at(-1)!;
  return { title: titleOf(topic), detail: listed([waitsFor(board, topic), who(board, last.name), ago(last.at), replies(topic)]), open: { thread: topic.id } };
};

const drawRefusal = ({ refused, repository, installUrl }: Refusal) => {
  if (refused === "too_often") return ui.nothing("Too many looks at once", "Wait a minute, then open this again.");
  if (refused === "not_accepted") return ui.nothing("You're invited to this board", `Open ${repository} on dibs in your browser and choose Join.`);
  if (refused !== "not_installed") return ui.nothing("GitHub doesn't answer", "dibs asks GitHub who may see a project. Open this again in a minute.");
  return ui.column(
    ui.nothing(`No board for ${repository}`, "It isn't on dibs yet, or you can't push to it on GitHub. An admin of the project can add it. In a fork, the board is at the original project."),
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
      const { thread: id, agent: name } = (at ?? {}) as { thread?: number; agent?: string };
      const opened = its.threads.find((topic) => topic.id === id && topic.messages.length > 0);
      const agent = its.agents.find((one) => one.name === name);
      if (agent) return drawAgent(its, agent);
      const isWaiting = its.threads.some((topic) => topic.awaitsYou && topic.yourBranches.length > 0);
      const here = { repository: thread.github?.repository ?? "", branch: isWaiting ? await thread.branch().catch(() => null) : null };
      return opened ? drawTopic(its, opened, here) : drawBoard(its, here);
    },
    actions: {
      answer(thread, about) {
        const { thread: id, repository } = (about ?? {}) as Asked;
        if (!Number.isSafeInteger(id) || !repository || repository !== thread.github?.repository) throw new Error("That channel isn't there any more");
        return thread.send(`Read channel t${id} on the dibs board of ${repository}, and answer it there.`);
      },
    },
  },
});
