import { extension, ui, type Thread } from "meh";

type Covered = { path: string; percent: number };

const REPORTS = ["coverage/lcov.info", "lcov.info", "coverage/coverage-summary.json"];
const LOW = 60;

const fromLcov = (text: string): Covered[] =>
  text
    .split("end_of_record")
    .map((record) => {
      const of = (key: string) => new RegExp(`^${key}:(.*)$`, "m").exec(record)?.[1] ?? "";
      const lines = Number(of("LF"));
      return { path: of("SF").trim(), percent: lines ? (100 * Number(of("LH"))) / lines : 100 };
    })
    .filter(({ path }) => path);

const fromSummary = (text: string): Covered[] =>
  Object.entries(JSON.parse(text) as Record<string, { lines: { pct: number } }>)
    .filter(([path]) => path !== "total")
    .map(([path, { lines }]) => ({ path, percent: Number(lines.pct) || 0 }));

const report = async (thread: Thread) => {
  for (const path of REPORTS) {
    const file = await thread.read(path).catch(() => undefined);
    if (file && "text" in file) return path.endsWith(".json") ? fromSummary(file.text) : fromLcov(file.text);
  }
  return undefined;
};

const ofChanges = async (thread: Thread) => {
  const all = await report(thread);
  if (!all) return undefined;
  const isIt = (a: string, b: string) => a === b || a.endsWith(`/${b}`) || b.endsWith(`/${a}`);
  return (await thread.changes())
    .flatMap(({ path }) => all.filter((one) => isIt(one.path, path)).map(({ percent }) => ({ path, percent })))
    .sort((a, b) => a.percent - b.percent);
};

export default extension({
  panel: {
    async glance(thread) {
      const all = await ofChanges(thread);
      if (!all) return { more: "No report yet" };
      if (!all.length) return { more: "Nothing measured" };
      const low = all.filter(({ percent }) => percent < LOW).length;
      return low ? { badge: low, more: `${low} below ${LOW}%` } : { more: "Changes are covered" };
    },

    async render(thread) {
      const all = await ofChanges(thread);
      if (!all) return ui.column(ui.text("There's no coverage report in this thread's folder."), ui.buttons(ui.button("Measure it", "measure", { primary: true })));
      if (!all.length) return ui.nothing("Nothing measured here", "The report has none of the files this thread changed.");
      return ui.column(
        ...all.map(({ path, percent }) => ui.meter(path, Math.round(percent))),
        ui.buttons(all.some(({ percent }) => percent < LOW) && ui.button("Test what isn't covered", "test", { primary: true }), ui.button("Measure again", "measure")),
      );
    },

    actions: {
      measure: (thread) => thread.send("Run the tests with coverage, and write the report to coverage/lcov.info. Don't commit it."),
      async test(thread) {
        const bare = ((await ofChanges(thread)) ?? []).filter(({ percent }) => percent < LOW).map(({ path }) => `- ${path}`);
        await thread.send(`Write tests for what your changes added to these, then measure the coverage again:\n\n${bare.join("\n")}`);
      },
    },
  },
});
