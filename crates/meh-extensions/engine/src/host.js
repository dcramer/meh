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

  const hostOf = (url) => /^https:\/\/([^/?#]*)/.exec(url)?.[1] ?? "It";

  const knownTo = ({ account, sends_to }) => ({ account, sends_to: sends_to ?? undefined });

  const answered = (url, { status, json }) => {
    if (status >= 200 && status < 300) return json;
    throw Object.assign(new Error(`${hostOf(url)} answered ${status}`), { status, json: json ?? undefined });
  };

  const readsOf = (known) => ({
    ...knownTo(known),
    get: async (url) => answered(String(url), await wants("get", { url: String(url) })),
  });

  const clickedOf = (known) => ({
    ...knownTo(known),
    post: async (url, body) => answered(String(url), await wants("post", { url: String(url), body: body ?? null })),
    send_threads_to: (to) => wants("send_threads_to", { to: to ?? null }),
  });

  const isInSettings = (view) => {
    if (view && "up" in view) throw new Error("ui.under works in a panel or a page, not in settings");
    return view;
  };

  const projectOf = (known) => ({ ...known, threads: () => wants("threads") });

  const draws = (what) => {
    if (typeof it[what] !== "function") throw new Error(`plugin.json has ${what === "settings" ? what : `a ${what}`}, and main.ts has none`);
    return it[what].bind(it);
  };

  globalThis.__load = (extension) => {
    if (![extension?.panel, extension?.page, extension?.settings].some((it) => typeof it === "function"))
      throw new Error("main.ts has to export default extension({ panel }), or one with a page or settings");
    it = extension;
  };
  const actionOf = (all, does) => {
    const action = all?.[does];
    if (!action) throw new Error(`there's no action called ${does}`);
    return action;
  };

  const clicks = async (all, does, its, about) => {
    try {
      await actionOf(all, does)(its, about);
    } catch (error) {
      throw error?.constructor === Error ? error.message : error;
    }
    return null;
  };

  const run = async ({ call, project, account, thread: known, at, does, about }) => {
    if (call === "page") return draws("page")(projectOf(project), at ?? undefined);
    if (call === "page_of_account") return draws("page")(readsOf(account), at ?? undefined);
    if (call === "settings") return isInSettings(await draws("settings")(readsOf(account), at));
    if (call === "click_in_settings") return clicks(it.settings_actions, does, clickedOf(account), about);
    const thread = threadOf(known);
    if (call === "glance") return it.glance?.(thread);
    if (call === "click") return clicks(it.actions, does, thread, about);
    if (call === "act") await actionOf(it.actions, does)(thread, about);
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
