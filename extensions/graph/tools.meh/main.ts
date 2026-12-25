import { extension, ui, type Listed } from "meh";

export type Data = null;

const MAX_TEXT_CHARS = 19_000;
const STATE_SUFFIX: Record<Listed["state"], string> = {
  needs_you: ", needs you",
  failed: ", failed",
  unread: ", unread",
  working: ", running",
  later: ", waiting",
  quiet: "",
};

const withActiveThreads = (all: Listed[]) => {
  const byId = new Map(all.map((it) => [it.id, it]));
  const rootOf = (thread: Listed): Listed => {
    const parent = byId.get(thread.parent ?? "");
    return parent ? rootOf(parent) : thread;
  };
  const activeRoots = new Set(all.filter((it) => it.state !== "quiet").map(rootOf));
  return all.filter((it) => activeRoots.has(rootOf(it)));
};

const asText = (all: Listed[]) => {
  const ids = new Set(all.map((it) => it.id));
  const children = new Map<string | undefined, Listed[]>();
  for (const it of all) {
    const parent = ids.has(it.parent ?? "") ? it.parent : undefined;
    children.set(parent, [...(children.get(parent) ?? []), it]);
  }
  const linesOf = (parent: string | undefined, indent: string): string[] =>
    (children.get(parent) ?? []).flatMap((it) => [`${indent}${it.title}${STATE_SUFFIX[it.state]}`, ...linesOf(it.id, `${indent}  `)]);
  const lines = linesOf(undefined, "");
  let length = 0;
  const fitting = lines.filter((line) => (length += line.length + 1) <= MAX_TEXT_CHARS);
  return [...fitting, ...(fitting.length < lines.length ? [`and ${lines.length - fitting.length} more`] : [])].join("\n");
};

const renderThreads = (all: Listed[]) => ui.html<Data>({ data: null, threads: all.map(({ id, parent }) => ({ thread: id, parent })), text: asText(all) });

export default extension({
  panel: {
    async render(thread) {
      const { id, title } = thread;
      return renderThreads([{ id, title, state: "quiet" }, ...(await thread.subthreads())]);
    },
  },

  page: {
    async render(project) {
      const threads = withActiveThreads(await project.threads());
      if (!threads.length) return ui.nothing("Nothing going on", "");
      return renderThreads(threads);
    },
  },
});
