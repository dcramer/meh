(() => {
  const { __ask: ask, __done: done, __failed: failed } = globalThis;
  for (const name of ["__ask", "__done", "__failed"]) delete globalThis[name];
  const waiting = new Map();
  let last = 0;
  let it;

  const wants = (name, about) => {
    last += 1;
    const asked = Promise.withResolvers();
    waiting.set(last, asked);
    ask(last, JSON.stringify({ look: name, ...about }));
    return asked.promise;
  };

  const words = (error) =>
    error instanceof Error ? `${error.message}\n${error.stack ?? ""}` : String(error);

  const threadOf = ({ kept, chosen, github, ...known }) => ({
    ...known,
    github: github ?? undefined,
    kept: kept ?? undefined,
    chosen: chosen ?? undefined,
    subthreads: () => wants("subthreads"),
    branch: () => wants("branch"),
    changes: () => wants("changes"),
    diff: (path) => wants("diff", { path }),
    list: (path = "") => wants("list", { path }),
    read: (path) => wants("read", { path }),
    send: (text) => wants("send", { text: String(text) }),
    start: ({ title, text, keep }) => wants("start", { title: String(title), text: String(text), keep }),
    async keep(what) {
      await wants("keep", { keep: what });
      this.kept = what ?? undefined;
    },
    async choose(what) {
      await wants("choose", { choice: what });
      this.chosen = what ?? undefined;
    },
  });

  const projectOf = (known) => ({ ...known, threads: () => wants("threads") });

  const draws = (what) => {
    if (typeof it[what] !== "function") throw new Error(`plugin.json has a ${what}, and main.ts has none`);
    return it[what].bind(it);
  };

  globalThis.__load = (extension) => {
    if (![extension?.panel, extension?.page].some((it) => typeof it === "function"))
      throw new Error("main.ts has to export default extension({ panel }), or one with a page");
    it = extension;
  };
  const run = async ({ call, project, thread: known, at, does, about }) => {
    if (call === "page") return draws("page")(projectOf(project), at ?? undefined);
    const thread = threadOf(known);
    if (call === "glance") return it.glance?.(thread);
    if (call === "act") {
      const action = it.actions?.[does];
      if (!action) throw new Error(`there's no action called ${does}`);
      await action(thread, about);
    }
    return draws("panel")(thread, at ?? undefined);
  };

  globalThis.__call = (asked) => {
    const ran = run(JSON.parse(asked)).then(async (answer) => {
      while (waiting.size) await Promise.allSettled([...waiting.values()].map(({ promise }) => promise));
      return answer;
    });
    ran.then(
      (answer) => done(JSON.stringify(answer ?? null)),
      (error) => failed(words(error)),
    );
  };
  globalThis.__answer = (id, isGood, words) => {
    const asked = waiting.get(id);
    waiting.delete(id);
    if (isGood) asked?.resolve(JSON.parse(words));
    else asked?.reject(new Error(words));
  };
})();
