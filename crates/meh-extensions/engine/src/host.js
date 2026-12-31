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

  const frozenOptions = (options) => Object.freeze({ ...(options ?? {}) });

  const threadOf = ({ kept, chosen, github, pull_request, options, ...known }) => ({
    ...known,
    ...looksOf,
    github: github ?? undefined,
    pull_request: pull_request ? onlyShown(pull_request) : undefined,
    options: frozenOptions(options),
    cache: cacheOf(),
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

  const olderThreadOf = ({ kept, chosen, github, options, ...known }) => ({
    ...known,
    ...looksOf,
    github: github ?? undefined,
    options: frozenOptions(options),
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

  const knownTo = ({ account, sends_to, options }) => ({
    account,
    sends_to: sends_to ?? undefined,
    options: frozenOptions(options),
    cache: cacheOf(),
  });

  const answered = (url, { status, json }) => {
    if (status >= 200 && status < 300) return json;
    throw Object.assign(new Error(`${hostOf(url)} answered ${status}`), { status, json: json ?? undefined });
  };

  const checkCacheValue = (value, seen = new Set()) => {
    if (value === null || typeof value === "boolean" || typeof value === "string") return value;
    if (typeof value === "number") {
      if (!Number.isFinite(value)) throw new Error("cache values must use finite numbers");
      return value;
    }
    if (value === undefined || typeof value !== "object") {
      throw new Error("cache.set value must be JSON (use cache.delete to remove)");
    }
    if (seen.has(value)) throw new Error("cache values cannot contain circular references");
    seen.add(value);
    try {
      if (typeof value.toJSON === "function") {
        checkCacheValue(value.toJSON(), seen);
        return value;
      }
      if (Array.isArray(value)) {
        for (let i = 0, n = value.length; i < n; i += 1) {
          if (!(i in value)) {
            throw new Error("cache.set value must be JSON (use cache.delete to remove)");
          }
          checkCacheValue(value[i], seen);
        }
        return value;
      }
      const keys = Object.keys(value);
      for (let i = 0, n = keys.length; i < n; i += 1) {
        const v = value[keys[i]];
        if (v !== undefined) checkCacheValue(v, seen);
      }
      return value;
    } finally {
      seen.delete(value);
    }
  };

  const checkCacheSetOptions = (options) => {
    if (options === undefined) return {};
    if (!options || typeof options !== "object" || Array.isArray(options)) {
      throw new Error("cache.set options must be an object");
    }
    if (options.ttl_ms === undefined) return {};
    if (typeof options.ttl_ms !== "number" || !Number.isSafeInteger(options.ttl_ms) || options.ttl_ms < 1) {
      throw new Error("cache.set options.ttl_ms must be a positive integer");
    }
    return { ttl_ms: options.ttl_ms };
  };

  const cacheOf = () => ({
    get: async (key) => {
      if (typeof key !== "string") throw new Error("cache.get expects a string key");
      const res = await wants("cache_get", { key });
      return res?.hit ? res.value : undefined;
    },
    set: async (key, value, options) => {
      if (typeof key !== "string") throw new Error("cache.set expects a string key");
      const checked = checkCacheValue(value);
      await wants("cache_set", { key, value: checked, ...checkCacheSetOptions(options) });
    },
    add: async (key, value, options) => {
      if (typeof key !== "string") throw new Error("cache.add expects a string key");
      const checked = checkCacheValue(value);
      const res = await wants("cache_add", { key, value: checked, ...checkCacheSetOptions(options) });
      return res?.added === true;
    },
    delete: async (key) => {
      if (typeof key !== "string") throw new Error("cache.delete expects a string key");
      await wants("cache_delete", { key });
    },
    clear: async (prefix) => {
      if (prefix !== undefined && typeof prefix !== "string") {
        throw new Error("cache.clear expects a string prefix");
      }
      await wants("cache_clear", prefix === undefined ? {} : { prefix });
    },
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

  const projectOf = ({ options, ...known }) => ({
    ...known,
    options: frozenOptions(options),
    cache: cacheOf(),
    threads: () => wants("threads"),
  });

  const httpOf = () => {
    const request = (url, options = {}) => {
      const method = String(options.method ?? "GET").toUpperCase();
      return wants("http", {
        method,
        url: String(url),
        ...(options.headers ? { headers: options.headers } : {}),
        ...(options.body !== undefined ? { body: options.body } : {}),
        ...(options.body_handle !== undefined ? { body_handle: String(options.body_handle) } : {}),
        ...(options.compress !== undefined ? { compress: String(options.compress) } : {}),
      });
    };
    return {
      request,
      get: (url, options = {}) => request(url, { ...options, method: "GET" }),
      post: (url, body, options = {}) => request(url, { ...options, method: "POST", ...(body !== undefined ? { body } : {}) }),
      put: (url, body, options = {}) => request(url, { ...options, method: "PUT", ...(body !== undefined ? { body } : {}) }),
      delete: (url, options = {}) => request(url, { ...options, method: "DELETE" }),
    };
  };

  const artifactOf = ({ saved, icon, idempotency_key, ...known }, clicked = false) => ({
    ...known,
    icon: icon ?? undefined,
    saved: saved ?? undefined,
    files: () => wants("artifact_files"),
    read: (path) => wants("artifact_read", { path: String(path) }),
    state: () => wants("artifact_state"),
    bundle: (options = {}) => wants("artifact_bundle", { include_state: options?.include_state ?? true }),
    ...(clicked
      ? {
          ...(idempotency_key ? { idempotency_key } : {}),
          async save(what) {
            await wants("artifact_save", { keep: what });
            this.saved = what ?? undefined;
          },
          http: httpOf(),
          cache: cacheOf(),
        }
      : {}),
  });

  const drawnArtifactOf = (known) => ({ ...artifactOf(known), cache: cacheOf() });

  const isFunction = (it) => typeof it === "function";
  const has = (what) => `plugin.json has ${what === "settings" ? what : `a ${what}`}, and main.ts has no`;
  const hasNamedPages = (it) =>
    Boolean(it?.pages && typeof it.pages === "object" && Object.values(it.pages).some((page) => isFunction(page?.render)));
  const hasWidgets = (it) =>
    Boolean(it?.widgets && typeof it.widgets === "object" && Object.values(it.widgets).some(isFunction));
  const hasTools = (it) =>
    Boolean(
      it?.tools &&
        typeof it.tools === "object" &&
        Object.values(it.tools).some((entry) => isFunction(entry) || isFunction(entry?.run)),
    );

  const shape = {
    threadOf,
    isOne: (it) =>
      ["panel", "artifact", "page", "settings"].some((part) => isFunction(it?.[part]?.render)) ||
      hasNamedPages(it) ||
      hasWidgets(it) ||
      hasTools(it),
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
    tool(name) {
      const entry = it?.tools?.[name];
      if (isFunction(entry)) return { run: entry.bind(it.tools) };
      if (entry && typeof entry === "object" && isFunction(entry.run)) {
        return {
          describe: isFunction(entry.describe) ? entry.describe.bind(entry) : undefined,
          run: entry.run.bind(entry),
        };
      }
      throw new Error(`plugin.json has tools.${name}, and main.ts has no tools.${name}`);
    },
    glance: (thread) => it.panel?.glance?.(thread),
    artifactGlance: (artifact) => it.artifact?.glance?.(artifact),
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
    tool() {
      throw new Error("tools need api 21");
    },
    glance: (thread) => it.glance?.(thread),
    artifactGlance: () => null,
    hasPageGlance: () => false,
    pageGlance: () => null,
    actions: (what) => (what === "panel" ? it.actions : it.settings_actions),
  };

  const { isOne, example, draws, widget, tool: toolOf, glance, artifactGlance, hasPageGlance, pageGlance, actions, threadOf: shown } = isOlder ? olderShape : shape;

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
    let feedback;
    try {
      feedback = await actionOf(all, does)(its, about);
    } catch (error) {
      throw error?.constructor === Error ? error.message : error;
    }
    if (feedback && typeof feedback === "object" && !Array.isArray(feedback)) {
      const out = {};
      if (typeof feedback.copy === "string") out.copy = feedback.copy;
      if (typeof feedback.toast === "string") out.toast = feedback.toast;
      if (out.copy !== undefined || out.toast !== undefined) return out;
    }
    return null;
  };

  const run = async ({ call, project, account, thread: known, artifact, at, reload, does, about, parts, pages, page, widgets, tools, tool, step, args, hosts, idempotency_key }) => {
    if (call === "check") {
      parts.forEach((part) => draws(part));
      (pages ?? []).forEach((id) => draws("page", id));
      (widgets ?? []).forEach((name) => widget(name));
      (tools ?? []).forEach((name) => toolOf(name));
      return;
    }
    if (call === "describe_tool") {
      const handler = toolOf(tool);
      if (!handler.describe) return null;
      const ctx = {
        ...(artifact ? { artifact: artifactOf(artifact, false) } : {}),
        hosts: Object.freeze([...(hosts ?? [])]),
      };
      try {
        return (await handler.describe(ctx, args ?? {})) ?? null;
      } catch (error) {
        throw error?.constructor === Error ? error.message : error;
      }
    }
    if (call === "run_tool") {
      const handler = toolOf(tool);
      const ctx = {
        ...(artifact ? { artifact: artifactOf(artifact, true) } : {}),
        hosts: Object.freeze([...(hosts ?? [])]),
        http: httpOf(),
        cache: cacheOf(),
        ...(idempotency_key ? { idempotency_key } : {}),
      };
      let out;
      try {
        out = await handler.run(ctx, args ?? {});
      } catch (error) {
        throw error?.constructor === Error ? error.message : error;
      }
      if (typeof out === "string") return { text: out };
      if (out && typeof out === "object" && !Array.isArray(out) && typeof out.text === "string") {
        return out;
      }
      throw new Error(`tools.${tool} must return a string or { text, data? }`);
    }
    if (call === "has_page_glance") return hasPageGlance(page);
    if (call === "page_glance") {
      const of = account ? readsOf(account) : projectOf(project);
      return (await pageGlance(page, of)) ?? null;
    }
    if (call === "artifact_glance") return (await artifactGlance(drawnArtifactOf(artifact))) ?? null;
    if (call === "artifact") return draws("artifact")(drawnArtifactOf(artifact), at ?? undefined);
    if (call === "click_in_artifact") return clicks(actions("artifact"), does, artifactOf(artifact, true), about);
    if (call === "widget") {
      const rendered = await widget(tool)(step);
      return rendered ?? null;
    }
    if (call === "page") return draws("page", page)(projectOf(project), at ?? undefined, { reload: Boolean(reload) });
    if (call === "page_of_account") return draws("page", page)(readsOf(account), at ?? undefined, { reload: Boolean(reload) });
    if (call === "settings") return isInSettings(await draws("settings")(readsOf(account), at));
    if (call === "click_in_settings") return clicks(actions("settings"), does, clickedOf(account), about);
    const thread = shown(known);
    if (call === "glance") return glance(thread);
    if (call === "click") return clicks(actions("panel"), does, thread, about);
    return draws("panel")(thread, at ?? undefined);
  };

  asks.calls(run);
})();
