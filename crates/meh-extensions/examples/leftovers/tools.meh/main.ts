import { extension, ui, type Panel, type Thread } from "meh";

type At = { change: string };
type Found = { path: string; line: number; text: string; kind: string };

const KINDS: [kind: string, looks: RegExp][] = [
  ["Conflict", /^(<{7}|>{7}) /],
  ["Only one test runs", /\b(describe|it|test)\.only\(/],
  ["Test turned off", /\b(describe|it|test)\.skip\(|@pytest\.mark\.skip|#\[ignore\b/],
  ["Debugging", /\bconsole\.(log|debug)\(|\bdebugger\b|\bdbg!\(|\bbreakpoint\(\)|\bimport pdb\b/],
  ["To do", /\b(TODO|FIXME|XXX|HACK)\b/],
];

const MOST_FILES = 200;

const added = (path: string, diff: string): Found[] => {
  const found: Found[] = [];
  let line = 0;
  let inside = false;
  for (const words of diff.split("\n")) {
    const start = /^@@ -\d+(?:,\d+)? \+(\d+)/.exec(words);
    if (start) {
      line = Number(start[1]);
      inside = true;
    } else if (inside && words.startsWith("+")) {
      const text = words.slice(1);
      const kind = KINDS.find(([, looks]) => looks.test(text))?.[0];
      if (kind) found.push({ path, line, text: text.trim(), kind });
      line += 1;
    } else if (inside && words.startsWith(" ")) {
      line += 1;
    }
  }
  return found;
};

const leftovers = async (thread: Thread) => {
  const changed = (await thread.changes()).filter((change) => change.added > 0);
  const some = changed.slice(0, MOST_FILES);
  const all = await Promise.all(some.map(async ({ path }) => added(path, await thread.diff(path))));
  return { all: all.flat(), missed: changed.length - some.length };
};

const count = (all: Found[]) => (all.length === 1 ? "1 to look at" : `${all.length} to look at`);

const panel: Panel<At> = {
  async glance(thread) {
    const { all } = await leftovers(thread);
    return all.length ? { badge: all.length, more: count(all) } : { more: "Nothing left behind" };
  },

  async render(thread, at) {
    if (at) return ui.diff(at.change, await thread.diff(at.change));
    const { all, missed } = await leftovers(thread);
    if (!all.length && !missed) return ui.nothing("Nothing left behind", "To-dos, debugging and skipped tests in the changes show up here.");
    return ui.column(
      missed > 0 && ui.quiet(`Only the first ${MOST_FILES} files were looked at.`),
      all.length > 0 && ui.buttons(ui.button("Clean them up", "clean", { primary: true })),
      ...KINDS.map(([kind]) => all.filter((one) => one.kind === kind))
        .filter((some) => some.length > 0)
        .flatMap((some) => [
          ui.heading(some[0]?.kind ?? ""),
          ui.rows<At>(some.map(({ path, line, text }) => ({ title: text, mono: true, detail: `${path}:${line}`, open: { change: path } }))),
        ]),
    );
  },

  actions: {
    async clean(thread) {
      const { all } = await leftovers(thread);
      if (!all.length) return;
      const list = all.map(({ path, line, kind, text }) => `- ${path}:${line} (${kind}): ${text}`).join("\n");
      await thread.send(`Your changes still have these. Finish or remove each one, and tell me about any that should stay:\n\n${list}`);
    },
  },
};

export default extension({ panel });
