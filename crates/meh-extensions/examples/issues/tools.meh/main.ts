import { extension, ui, visible, type Row, type Thread } from "meh";

type Person = { login: string };
type Issue = {
  number: number;
  title: string;
  html_url: string;
  state: "open" | "closed";
  body: string | null;
  user: Person | null;
  assignees: Person[];
  labels: { name: string }[];
  comments: number;
  pull_request?: unknown;
};
type Comment = { body: string | null; user: Person | null };
type Kept = { number: number; title: string };
type Message = { kept: Kept; title: string; text: string };
type At = { issue: number };

const PER_PAGE = 100;
const PAGES = 3;
const COMMENTS = 50;

const of = (thread: Thread) => `https://api.github.com/repos/${thread.github?.repository}/issues`;

const open = async (thread: Thread) => {
  const found: Issue[] = [];
  for (let page = 1; page <= PAGES; page += 1) {
    const some = await thread.ask<Issue[]>(`${of(thread)}?state=open&per_page=${PER_PAGE}&page=${page}`);
    found.push(...some);
    if (some.length < PER_PAGE) return { issues: found.filter((it) => !it.pull_request), more: false };
  }
  return { issues: found.filter((it) => !it.pull_request), more: true };
};

const whole = async (thread: Thread, number: number) => {
  const issue = await thread.ask<Issue>(`${of(thread)}/${number}`);
  const comments = issue.comments ? await thread.ask<Comment[]>(`${of(thread)}/${number}/comments?per_page=${COMMENTS}`) : [];
  return { issue, comments };
};

const message = (issue: Issue, comments: Comment[]): Message => {
  const title = visible(issue.title);
  const text = [
    `Fix issue #${issue.number}: ${title}`,
    issue.html_url,
    visible(issue.body),
    ...comments.map((it) => `${it.user?.login ?? "Someone"} commented:\n\n${visible(it.body)}`),
  ];
  return { kept: { number: issue.number, title }, title, text: text.filter(Boolean).join("\n\n") };
};

const isMine = (thread: Thread, issue: Issue) => issue.assignees.some(({ login }) => login === thread.github?.me);

const row = (issue: Issue): Row<At> => ({
  title: visible(issue.title),
  detail: `#${issue.number}`,
  open: { issue: issue.number },
});

const list = async (thread: Thread) => {
  const { issues, more } = await open(thread);
  if (!issues.length) return ui.nothing("No open issues", `${thread.github?.repository} has none.`);
  const mine = issues.filter((it) => isMine(thread, it));
  const others = issues.filter((it) => !isMine(thread, it));
  return ui.rows(
    [...mine.map((it): Row<At> => ({ ...row(it), icon: "person" })), ...others.map(row)],
    { find: more ? `Find in the newest ${issues.length}` : "Find an issue" },
  );
};

const one = async (thread: Thread, number: number, kept?: Kept) => {
  const { issue, comments } = await whole(thread, number);
  const isIts = kept?.number === number;
  const says = message(issue, comments);
  const about = [`#${number}`, issue.user && `by ${issue.user.login}`, issue.state === "closed" && "closed", ...issue.labels.map(({ name }) => name)];
  return ui.column(
    ui.heading(says.title),
    ui.quiet(about.filter(Boolean).join(" · ")),
    ui.markdown(issue.body || "No description."),
    ...comments.flatMap((it) => [ui.heading(it.user?.login ?? "Someone"), ui.markdown(it.body)]),
    issue.comments > comments.length && ui.quiet(`${issue.comments - comments.length} more comments are on GitHub.`),
    ui.buttons(
      !isIts && ui.button("Start a thread", "start", { about: says, primary: true }),
      !isIts && ui.button("Send to this thread", "send", { about: says }),
      ui.link("Open on GitHub", issue.html_url),
    ),
  );
};

export default extension<At | { all: true }>({
  glance(thread) {
    const kept = thread.kept as Kept | undefined;
    return kept ? { says: `#${kept.number}`, more: kept.title } : undefined;
  },

  async panel(thread, at) {
    if (!thread.github) return ui.nothing("Not on GitHub", "This project has no repository there.");
    if (!thread.github.me) return ui.nothing("Not signed in to GitHub", "Sign in under Settings > Connectors.");
    const kept = thread.kept as Kept | undefined;
    if (at && "all" in at) return list(thread);
    if (at) return ui.under(kept ? { all: true } : null, await one(thread, at.issue, kept));
    if (!kept) return list(thread);
    return ui.column(await one(thread, kept.number, kept), ui.rows([{ title: "All open issues", open: { all: true } }]));
  },

  actions: {
    async start(thread, about) {
      const { title, text, kept } = about as Message;
      await thread.start({ title, text, keep: kept });
    },
    async send(thread, about) {
      const { text, kept } = about as Message;
      await thread.send(text);
      await thread.keep(kept);
    },
  },
});
