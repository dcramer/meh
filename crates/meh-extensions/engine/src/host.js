(() => {
  const { __asks: asks, __is_older: isOlder } = globalThis;
  for (const name of ["__asks", "__is_older"]) delete globalThis[name];
  let it;

  const wants = (name, about) => asks.wants({ look: name, ...about });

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

  const checkParam = (value) => {
    if (value === null) return null;
    if (typeof value === "string") return value;
    if (typeof value === "number") {
      if (!Number.isFinite(value)) throw new Error("SQL parameters must be finite numbers");
      if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
        throw new Error("SQL integer parameter is outside JavaScript's safe integer range");
      }
      return value;
    }
    throw new Error("SQL parameters can only be null, finite numbers, or strings");
  };

  const checkParams = (params = []) => {
    if (!Array.isArray(params)) throw new Error("SQL params must be an array");
    return params.map(checkParam);
  };

  const checkStatements = (statements) => {
    if (!Array.isArray(statements)) throw new Error("db.batch expects an array of statements");
    return statements.map((item) => {
      if (!item || typeof item !== "object" || typeof item.sql !== "string") {
        throw new Error("each batch statement needs a sql string");
      }
      return { sql: item.sql, params: checkParams(item.params) };
    });
  };

  const dbOf = () => ({
    query: async (sql, params) => {
      if (typeof sql !== "string") throw new Error("db.query expects a SQL string");
      return wants("db_query", { sql, params: checkParams(params) });
    },
    exec: async (sql, params) => {
      if (typeof sql !== "string") throw new Error("db.exec expects a SQL string");
      return wants("db_exec", { sql, params: checkParams(params) });
    },
    batch: async (statements) => wants("db_batch", { statements: checkStatements(statements) }),
  });

  const checkGetOptions = (options) => {
    if (options === undefined) return {};
    if (!options || typeof options !== "object" || Array.isArray(options)) {
      throw new Error("get options must be an object");
    }
    if (options.pages === undefined) return {};
    if (typeof options.pages !== "number" || !Number.isSafeInteger(options.pages) || options.pages < 1 || options.pages > 0xffffffff) {
      throw new Error("get options.pages must be a positive integer");
    }
    return { max_pages: options.pages };
  };

  const readsOf = (known) => ({
    ...knownTo(known),
    get: async (url, options) => answered(String(url), await wants("get", { url: String(url), ...checkGetOptions(options) })),
  });

  const clickedOf = (known) => ({
    ...knownTo(known),
    post: async (url, body) => answered(String(url), await wants("post", { url: String(url), body: body ?? null })),
    send_threads_to: (to) => wants("send_threads_to", { to: to ?? null }),
  });

  const isInSettings = (view) => {
    if (view && "up" in view) throw new Error("ui.under works in a panel or a page, not in settings");
    if (view && "updated_ms" in view) throw new Error("ui.updated works in a panel or a page, not in settings");
    return view;
  };

  const projectOf = (known) => ({ ...known, threads: () => wants("threads") });

  const isFunction = (it) => typeof it === "function";
  const has = (what) => `plugin.json has ${what === "settings" ? what : `a ${what}`}, and main.ts has no`;
  const hasNamedPages = (it) =>
    Boolean(it?.pages && typeof it.pages === "object" && Object.values(it.pages).some((page) => isFunction(page?.render)));
  const hasWidgets = (it) =>
    Boolean(it?.widgets && typeof it.widgets === "object" && Object.values(it.widgets).some(isFunction));

  const shape = {
    threadOf,
    isOne: (it) => ["panel", "page", "settings"].some((part) => isFunction(it?.[part]?.render)) || hasNamedPages(it) || hasWidgets(it),
    example: "extension({ panel: { render } })",
    draws(what, page) {
      if (what === "page" && page) {
        if (!isFunction(it.pages?.[page]?.render)) {
          throw new Error(`plugin.json has pages.${page}, and main.ts has no pages.${page}.render`);
        }
        return it.pages[page].render.bind(it.pages[page]);
      }
      if (!isFunction(it[what]?.render)) throw new Error(`${has(what)} ${what}.render`);
      return it[what].render.bind(it[what]);
    },
    widget(tool) {
      if (!isFunction(it?.widgets?.[tool])) {
        throw new Error(`plugin.json has widgets.${tool}, and main.ts has no widgets.${tool}`);
      }
      return it.widgets[tool].bind(it.widgets);
    },
    glance: (thread) => it.panel?.glance?.(thread),
    hasPageGlance(page) {
      const target = page ? it.pages?.[page] : it.page;
      return isFunction(target?.glance);
    },
    pageGlance(page, of) {
      const target = page ? it.pages?.[page] : it.page;
      return isFunction(target?.glance) ? target.glance(of) : null;
    },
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
    widget() {
      throw new Error("widgets need api 20");
    },
    glance: (thread) => it.glance?.(thread),
    hasPageGlance: () => false,
    pageGlance: () => null,
    actions: (what) => (what === "panel" ? it.actions : it.settings_actions),
  };

  const { isOne, example, draws, widget, glance, hasPageGlance, pageGlance, actions, threadOf: shown } = isOlder ? olderShape : shape;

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

  const run = async ({ call, project, account, thread: known, at, reload, does, about, parts, pages, page, widgets, tool, step }) => {
    if (call === "check") {
      parts.forEach((part) => draws(part));
      (pages ?? []).forEach((id) => draws("page", id));
      (widgets ?? []).forEach((name) => widget(name));
      return;
    }
    if (call === "has_page_glance") return hasPageGlance(page);
    if (call === "page_glance") {
      const of = account ? { ...readsOf(account), db: dbOf() } : projectOf(project);
      return (await pageGlance(page, of)) ?? null;
    }
    if (call === "widget") {
      const rendered = await widget(tool)(step);
      return rendered ?? null;
    }
    if (call === "page") return draws("page", page)(projectOf(project), at ?? undefined, { reload: Boolean(reload) });
    if (call === "page_of_account") return draws("page", page)({ ...readsOf(account), db: dbOf() }, at ?? undefined, { reload: Boolean(reload) });
    if (call === "settings") return isInSettings(await draws("settings")(readsOf(account), at));
    if (call === "click_in_settings") return clicks(actions("settings"), does, clickedOf(account), about);
    const thread = shown(known);
    if (call === "glance") return glance(thread);
    if (call === "click") return clicks(actions("panel"), does, thread, about);
    return draws("panel")(thread, at ?? undefined);
  };

  asks.calls(run);
})();
