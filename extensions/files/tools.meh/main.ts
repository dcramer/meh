import { extension, ui, type Change, type Entry, type Panel, type Row, type Step, type Thread } from "meh";

type At = { file?: string; line?: number; typed?: string; found?: string; from?: string };

const at = (path: string) => (path ? { file: path } : undefined);
const isOutside = (path: string) => /^(\/|~\/|\.\.\/|[A-Za-z]:)/.test(path);
const above = (path: string) => path.split("/").slice(0, -1).join("/");
const inside = (path: string, name: string) => (path ? `${path}/${name}` : name);
const name = (path: string) => path.split("/").at(-1) ?? path;

type Changed = { files: Map<string, Change>; folders: Set<string> };

const changes = async (thread: Thread): Promise<Changed> => {
  const all = await thread.changes().catch((): Change[] => []);
  const folders = new Set<string>();
  for (const { path } of all) {
    for (let up = above(path); up && !folders.has(up); up = above(up)) folders.add(up);
  }
  return { files: new Map(all.map((its) => [its.path, its])), folders };
};

const file = (path: string, changed: Changed, detail = "", open: At = { file: path }): Row<At> => {
  const its = changed.files.get(path);
  const counts: Row["counts"] = its && its.added + its.removed ? [its.added, its.removed] : undefined;
  return { icon: "file", title: name(path), mono: true, detail: detail || (its && !counts ? "edited" : ""), counts, open };
};

const folder = (path: string, changed: Changed): Row<At> => {
  const detail = changed.folders.has(path) ? "edited" : "";
  return { icon: "folder", title: name(path), mono: true, detail, open: { file: path } };
};

const found = async (thread: Thread, typed: string, from: string) => {
  const paths = await thread.search(typed);
  const changed = await changes(thread);
  const rows = paths.map((path) => file(path, changed, above(path), { file: path, found: typed, from }));
  return rows.length ? ui.rows(rows) : ui.quiet("Nothing matches.");
};

const show = async (thread: Thread, path: string, line?: number) => {
  const its = await thread.read(path);
  return "text" in its ? ui.code(path, its.text, { line, saves: true }) : ui.file(path);
};

const order = (a: Entry, b: Entry) => Number(b.folder) - Number(a.folder) || (a.name < b.name ? -1 : 1);

const list = async (thread: Thread, path: string, entries: Entry[]) => {
  const changed = await changes(thread);
  const row = (entry: Entry) => (entry.folder ? folder : file)(inside(path, entry.name), changed);
  return ui.rows(entries.sort(order).map(row));
};

const trail = (thread: Thread, path: string): Step[] => {
  const parts = path.split("/");
  const steps = parts.map((label, at) => ({ label, open: { file: parts.slice(0, at + 1).join("/") } }));
  return [{ label: thread.project || "Files", open: null }, ...steps];
};

const panel: Panel<At> = {
  async render(thread, its) {
    const { file: path = "", line, typed, found: words, from = "" } = its ?? {};
    const label = "Find a file";
    if (typed) return ui.search({ label, typed, open: at(path) }, await found(thread, typed, path));
    const entries = await thread.list(path);
    const view = entries ? await list(thread, path, entries) : await show(thread, path, line);
    if (words) {
      const up = { ...at(from), typed: words };
      return ui.search({ label, typed: words, open: at(from) }, ui.under(up, view, { trail: trail(thread, path) }));
    }
    if (!path || isOutside(path)) return ui.search({ label }, view);
    const up = at(above(path));
    return ui.search({ label, open: entries ? at(path) : up }, ui.under(up ?? null, view, { trail: trail(thread, path) }));
  },
};

export default extension({ panel });
