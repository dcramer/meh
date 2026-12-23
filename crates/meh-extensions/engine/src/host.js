(() => {
  const { __ask: ask, __done: done, __failed: failed, __is_older: isOlder } = globalThis;
  for (const name of ["__ask", "__done", "__failed", "__is_older"]) delete globalThis[name];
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

  const looksOf = {
    subthreads: () => wants("subthreads"),
    branch: () => wants("branch"),
    changes: () => wants("changes"),
    diff: (path) => wants("diff", { path }),
    list: (path = "") => wants("list", { path }),
    read: (path) => wants("read", { path }),
    search: (words) => wants("search", { words: String(words) }),
    send: (text) => wants("send", { text: String(text) }),
  };
  const starts = ({ title, text }, keep) => wants("start", { title: String(title), text: String(text), keep });

  const onlyShown = ({ number, url, state }) => ({ number, url, state });

  const threadOf = ({ kept, chosen, github, pull_request, ...known }) => ({
    ...known,
    ...looksOf,
    github: github ?? undefined,
    pull_request: pull_request ? onlyShown(pull_request) : undefined,
    saved: kept ?? undefined,
    saved_for_project: chosen ?? undefined,
    start: (it) => starts(it, it.save),
    async save(what) {
      await wants("keep", { keep: what });
      this.saved = what ?? undefined;
    },
    async save_for_project(what) {
      await wants("choose", { choice: what });
      this.saved_for_project = what ?? undefined;
    },
  });

  const olderThreadOf = ({ kept, chosen, github, ...known }) => ({
    ...known,
    ...looksOf,
    github: github ?? undefined,
    kept: kept ?? undefined,
    chosen: chosen ?? undefined,
    start: (it) => starts(it, it.keep),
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

  const isFunction = (it) => typeof it === "function";
  const has = (what) => `plugin.json has ${what === "settings" ? what : `a ${what}`}, and main.ts has no`;

  const shape = {
    threadOf,
    isOne: (it) => ["panel", "page", "settings"].some((part) => isFunction(it?.[part]?.render)),
    example: "extension({ panel: { render } })",
    draws(what) {
      if (!isFunction(it[what]?.render)) throw new Error(`${has(what)} ${what}.render`);
      return it[what].render.bind(it[what]);
    },
    glance: (thread) => it.panel?.glance?.(thread),
    actions: (what) => it[what]?.actions,
  };

  const olderShape = {
    threadOf: olderThreadOf,
    isOne: (it) => ["panel", "page", "settings"].some((part) => isFunction(it?.[part])),
    example: "extension({ panel })",
    draws(what) {
      if (!isFunction(it[what])) throw new Error(`${has(what)}ne`);
      return it[what].bind(it);
    },
    glance: (thread) => it.glance?.(thread),
    actions: (what) => (what === "panel" ? it.actions : it.settings_actions),
  };

  const { isOne, example, draws, glance, actions, threadOf: shown } = isOlder ? olderShape : shape;

  const load = (extension) => {
    if (!isOne(extension)) throw new Error(`main.ts has to export default ${example}, or one with a page or settings`);
    it = extension;
  };
  const onlyThis = { get: () => load, set: () => {} };
  Object.defineProperty(globalThis, "__load", isOlder ? { value: load, writable: true } : onlyThis);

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

  const run = async ({ call, project, account, thread: known, at, does, about, parts }) => {
    if (call === "check") return void parts.forEach(draws);
    if (call === "page") return draws("page")(projectOf(project), at ?? undefined);
    if (call === "page_of_account") return draws("page")(readsOf(account), at ?? undefined);
    if (call === "settings") return isInSettings(await draws("settings")(readsOf(account), at));
    if (call === "click_in_settings") return clicks(actions("settings"), does, clickedOf(account), about);
    const thread = shown(known);
    if (call === "glance") return glance(thread);
    if (call === "click") return clicks(actions("panel"), does, thread, about);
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
