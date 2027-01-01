import { extension, ui } from "meh";

export default extension({
  widgets: {
    get_item(step) {
      if (step.status !== "done") return;
      const item = step.structured as { id?: string; name?: string; url?: string } | undefined;
      if (!item?.id || !item.name) return;
      return ui.column(
        ui.heading(`${item.id} · ${item.name}`),
        ui.facts({ ID: item.id }),
        item.url && ui.buttons(ui.link("Open", item.url)),
      );
    },
  },
});
