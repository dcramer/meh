import { extension, ui } from "meh";

export default extension({
  panel: {
    async glance(thread) {
      const changes = await thread.changes();
      return { more: changes.length === 1 ? "1 file changed" : `${changes.length} files changed` };
    },

    async render(thread) {
      const changes = await thread.changes();
      return ui.column(
        ui.text(`This panel belongs to "${thread.title}".`),
        changes.length > 0 && ui.rows(changes.map(({ path, added, removed }) => ({ title: path, mono: true, counts: [added, removed] }))),
        ui.buttons(ui.button("Explain the changes", "explain")),
      );
    },

    actions: {
      explain: (thread) => thread.send("Explain what you changed, in two sentences."),
    },
  },
});
