import { extension, ui } from "meh";

export default extension({
  async glance(thread) {
    const screen = await thread.screen();
    return screen ? { says: screen.says } : undefined;
  },
  async panel(thread) {
    if (await thread.screen()) return ui.screen();
    return ui.nothing("No page open", "When an agent opens one, you can watch and use it here.");
  },
});
