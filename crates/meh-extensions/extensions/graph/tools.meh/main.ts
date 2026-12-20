import { extension, ui, type Listed } from "meh";

const box = ({ id, parent }: Listed) => ({ thread: id, below: parent });

const going = (all: Listed[]) => {
  const known = new Map(all.map((it) => [it.id, it]));
  const top = (it: Listed): Listed => {
    const above = known.get(it.parent ?? "");
    return above ? top(above) : it;
  };
  const tops = new Set(all.filter((it) => it.state !== "quiet").map(top));
  return all.filter((it) => tops.has(top(it)));
};

export default extension({
  async page(project) {
    const threads = going(await project.threads());
    if (!threads.length) return ui.nothing("Nothing going on", "Threads that work show up here, with the ones they started.");
    return ui.graph(threads.map(box));
  },

  async panel(thread) {
    const below = await thread.subthreads();
    if (!below.length) return ui.nothing("No subthreads", "The ones it starts show up here.");
    return ui.graph([{ thread: thread.id }, ...below.map(box)]);
  },
});
