import { extension, ui, type Entry, type Row, type Thread } from "meh";

type At = { file: string; line?: number };

const above = (path: string) => path.split("/").slice(0, -1).join("/");
const inside = (folder: string, name: string) => (folder ? `${folder}/${name}` : name);

const show = async (thread: Thread, path: string, line?: number) => {
  const file = await thread.read(path);
  if ("text" in file) return ui.code(path, file.text, { line });
  return ui.nothing(path, "too_big" in file ? "Too big to show here." : "Not a text file.");
};

const order = (a: Entry, b: Entry) => Number(b.folder) - Number(a.folder) || (a.name < b.name ? -1 : 1);

export default extension<At>({
  async panel(thread, at) {
    const path = at?.file ?? "";
    const up = { file: above(path) };
    const entries = await thread.list(path);
    if (!entries && path.startsWith("/")) return show(thread, path, at?.line);
    if (!entries) return ui.under(up, await show(thread, path, at?.line));
    const changed = (await thread.changes()).map((change) => change.path);
    const row = ({ name, folder }: Entry): Row<At> => {
      const its = inside(path, name);
      const edited = changed.some((one) => (folder ? one.startsWith(`${its}/`) : one === its));
      return { icon: folder ? "folder" : "file", title: name, mono: true, detail: edited ? "edited" : "", open: { file: its } };
    };
    const back: Row<At>[] = path ? [{ icon: "folder", title: "..", mono: true, open: up }] : [];
    return ui.under(up, ui.rows([...back, ...entries.sort(order).map(row)]));
  },
});
