import { extension, ui, type Panel } from "meh";

type At = { only: "working" };
export type Data = { only: "working" | "all" };

const panel: Panel<At> = {
  async render(thread, at) {
    const all = await thread.subthreads();
    if (!all.length) return ui.nothing("No subthreads", "Threads that this one starts show up here.");
    const shown = at ? all.filter((it) => it.state === "working") : all;
    return ui.html<Data>({
      data: { only: at?.only ?? "all" },
      threads: shown.map((it) => ({ thread: it.id })),
      text: shown.map((it) => `${it.title}: ${it.state}`).join("\n") || "None of its subthreads is working",
    });
  },

  actions: {
    asks: (thread, about) => thread.send(`Ask the subthread "${about as string}" how far it is, and what's left.`),
  },
};

export default extension({ panel });
