import { extension, ui, type Panel } from "meh";

type At = { file: string };

const LONG = 200;

const panel: Panel<At> = {
  async glance(thread) {
    const long = (await thread.changes()).filter((it) => it.added > LONG);
    return long.length ? { more: `${long.length} over ${LONG} lines` } : undefined;
  },

  async render(thread, at) {
    if (at) return ui.diff(at.file, await thread.diff(at.file));
    const long = (await thread.changes()).filter((it) => it.added > LONG);
    if (!long.length) return ui.nothing("Nothing long", `No file got more than ${LONG} new lines.`);
    const paths = long.map((it) => it.path);
    return ui.column(
      ui.rows<At>(long.map((it) => ({ title: it.path, mono: true, counts: [it.added, it.removed], open: { file: it.path } }))),
      ui.buttons(ui.button("Split them up", "split", { about: paths, primary: true })),
    );
  },

  actions: {
    split: (thread, about) => thread.send(`Split these into smaller files:\n\n${(about as string[]).join("\n")}`),
  },
};

export default extension({ panel });
