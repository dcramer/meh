import { extension, ui, type Listed } from "meh";

export type Data = null;

const LONGEST = 19_000;
const SAYS: Record<Listed["state"], string> = {
  needs_you: ", needs you",
  failed: ", failed",
  unread: ", unread",
  working: ", running",
  later: ", waiting",
  quiet: "",
};

const going = (all: Listed[]) => {
  const known = new Map(all.map((it) => [it.id, it]));
  const top = (it: Listed): Listed => {
    const above = known.get(it.parent ?? "");
    return above ? top(above) : it;
  };
  const tops = new Set(all.filter((it) => it.state !== "quiet").map(top));
  return all.filter((it) => tops.has(top(it)));
};

const inWords = (all: Listed[]) => {
  const known = new Set(all.map((it) => it.id));
  const below = new Map<string | undefined, Listed[]>();
  for (const it of all) {
    const parent = known.has(it.parent ?? "") ? it.parent : undefined;
    below.set(parent, [...(below.get(parent) ?? []), it]);
  }
  const lines = (parent: string | undefined, before: string): string[] =>
    (below.get(parent) ?? []).flatMap((it) => [`${before}${it.title}${SAYS[it.state]}`, ...lines(it.id, `${before}  `)]);
  const whole = lines(undefined, "");
  let length = 0;
  const shown = whole.filter((line) => (length += line.length + 1) <= LONGEST);
  return [...shown, ...(shown.length < whole.length ? [`and ${whole.length - shown.length} more`] : [])].join("\n");
};

const draws = (all: Listed[]) =>
  ui.html<Data>({ data: null, threads: all.map(({ id, parent }) => ({ thread: id, below: parent })), text: inWords(all) });

export default extension({
  panel: {
    async render(thread) {
      const { id, title } = thread;
      return draws([{ id, title, state: "quiet" }, ...(await thread.subthreads())]);
    },
  },

  page: {
    async render(project) {
      const threads = going(await project.threads());
      if (!threads.length) return ui.nothing("Nothing going on", "");
      return draws(threads);
    },
  },
});
