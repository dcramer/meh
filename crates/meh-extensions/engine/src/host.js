(() => {
  const { __ask: ask, __done: done, __failed: failed, __visible: visible } = globalThis;
  for (const name of ["__ask", "__done", "__failed", "__visible"]) delete globalThis[name];
  const waiting = new Map();
  let last = 0;
  let it;
  let says = String;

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
    branch: () => wants("branch"),
    screen: () => wants("screen"),
    changes: () => wants("changes"),
    diff: (path) => wants("diff", { path }),
    list: (path = "") => wants("list", { path }),
    read: (path) => wants("read", { path }),
    ask: (url) => wants("ask", { url }),
    call: (service, tool, input = {}) => wants("call", { service, tool, input }),
    send: (text) => wants("send", { text: says(text) }),
    start: ({ title, text, keep }) => wants("start", { title: says(title), text: says(text), keep }),
    async keep(what) {
      await wants("keep", { keep: what });
      this.kept = what ?? undefined;
    },
    async choose(what) {
      await wants("choose", { choice: what });
      this.chosen = what ?? undefined;
    },
  });

  globalThis.__load = (extension) => {
    if (typeof extension?.panel !== "function") throw new Error("main.ts has to export default extension({ panel })");
    it = extension;
  };
  const run = async ({ call, thread: known, at, does, about, asks }) => {
    says = asks ? visible : String;
    const thread = threadOf(known);
    if (call === "glance") return it.glance?.(thread);
    if (call === "act") {
      const action = it.actions?.[does];
      if (!action) throw new Error(`there's no action called ${does}`);
      await action(thread, about);
    }
    return it.panel(thread, at ?? undefined);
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
