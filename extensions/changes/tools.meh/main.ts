import { extension, ui, type Change, type Panel } from "meh";

type At = { change: string };

const total = (changes: Change[], of: "added" | "removed") => changes.reduce((sum, change) => sum + change[of], 0);

const panel: Panel<At> = {
  async glance(thread) {
    const changes = await thread.changes();
    if (!changes.length) return;
    return {
      badge: changes.length,
      counts: [total(changes, "added"), total(changes, "removed")],
      more: changes.length === 1 ? "1 file" : `${changes.length} files`,
    };
  },

  async render(thread, at) {
    if (at) return ui.diff(at.change, await thread.diff(at.change));
    const changes = await thread.changes();
    if (!changes.length) return ui.nothing("No changes yet", "Files the agent edits show up here.");
    return ui.column(
      !thread.is_chat && !thread.pull_request && ui.buttons(ui.button("Open a pull request", "open", { primary: true })),
      ui.rows<At>(
        changes.map(({ path, added, removed }) => ({ title: path, mono: true, counts: [added, removed], open: { change: path } })),
      ),
    );
  },

  actions: {
    open(thread) {
      if (thread.pull_request) throw new Error("This thread has a pull request already.");
      return thread.send("Commit what's left, then open a pull request with meh's pr_open tool.");
    },
  },
};

export default extension({ panel });
