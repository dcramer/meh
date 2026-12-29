(() => {
  const { wants, calls } = globalThis.__asks;
  for (const name of ["__asks", "__is_older"]) delete globalThis[name];
  const tests = [];
  let samples = {};
  let going = 0;
  let missing;

  const LONGEST = 300;
  const KINDS = ["thread", "project", "account"];
  const NOTHING = { sent: [], started: [], saved: [], saved_for_project: [], posted: [], sends_threads_to: [] };
  const DB_ID = Symbol("db");

  const isFunction = (it) => typeof it === "function";
  const isObject = (it) => typeof it === "object" && it !== null;
  const place = () => new Error().stack;
  const thrown = (words, stack) => Object.assign(new Error(words), { stack });

  const whole = (it) => {
    if (typeof it === "string") return JSON.stringify(it);
    if (typeof it === "bigint") return `${it}n`;
    if (isFunction(it)) return it.name || "a function";
    if (it instanceof Error) return `${it.name}: ${it.message}`;
    if (it instanceof Map || it instanceof Set) return `${it.constructor.name} ${whole([...it])}`;
    if (!isObject(it) || it instanceof RegExp || it instanceof Date) return String(it);
    try {
      return JSON.stringify(it) ?? String(it);
    } catch {
      return String(it);
    }
  };
  const shown = (it) => {
    const words = whole(it);
    return words.length > LONGEST ? `${words.slice(0, LONGEST)}…` : words;
  };

  const inside = (it) => Reflect.ownKeys(it).filter((key) => Object.prototype.propertyIsEnumerable.call(it, key));
  const isOnlyItself = (it) => [Promise, WeakMap, WeakSet].some((kind) => it instanceof kind);
  const bytes = (it) => new Uint8Array(it.buffer ?? it, it.byteOffset ?? 0, it.byteLength);
  const hasBytes = (it) => it instanceof ArrayBuffer || it instanceof DataView;
  const isSame = (one, other) => !differs(one, other);
  const isBoxed = (it) => [Number, String, Boolean, Date].some((kind) => it instanceof kind);

  const differs = (one, other, at = "", seen = new Map()) => {
    const here = { at, one, other };
    if (Object.is(one, other)) return undefined;
    if (!isObject(one) || !isObject(other)) return here;
    if (Object.getPrototypeOf(one) !== Object.getPrototypeOf(other) || Array.isArray(one) !== Array.isArray(other)) return here;
    if (seen.get(one) === other) return undefined;
    seen.set(one, other);
    if (isOnlyItself(one)) return here;
    if (hasBytes(one) && String(bytes(one)) !== String(bytes(other))) return here;
    if (isBoxed(one) && !Object.is(one.valueOf(), other.valueOf())) return here;
    if (one instanceof RegExp && (String(one) !== String(other) || one.lastIndex !== other.lastIndex)) return here;
    if (one instanceof Error && (one.message !== other.message || one.name !== other.name)) return here;
    if (one instanceof Error) {
      const its = ["cause", "errors"].find((key) => Object.hasOwn(one, key) !== Object.hasOwn(other, key) || !isSame(one[key], other[key]));
      if (its) return { at: `${at}.${its}`, one: one[its], other: other[its] };
    }
    if (one instanceof Map || one instanceof Set) {
      const left = [...other];
      const isIn = (its) => {
        const found = left.findIndex((it) => isSame(its, it));
        if (found >= 0) left.splice(found, 1);
        return found >= 0;
      };
      if (one.size !== other.size || ![...one].every(isIn)) return here;
    }
    if (Array.isArray(one) && one.length !== other.length) return here;
    for (const key of new Set([...inside(one), ...inside(other)])) {
      const within = `${at}${Array.isArray(one) ? `[${String(key)}]` : `.${String(key)}`}`;
      if (!Object.hasOwn(one, key) || !Object.hasOwn(other, key)) return { at: within, one: one[key], other: other[key] };
      const its = differs(one[key], other[key], within, seen);
      if (its) return its;
    }
    return undefined;
  };

  let unwaited = new Set();
  class Waits extends Promise {
    static get [Symbol.species]() {
      return Promise;
    }
    then(...what) {
      unwaited.delete(this);
      return super.then(...what);
    }
  }
  const waits = (its) => {
    const it = new Waits((good, bad) => its.then(good, bad));
    unwaited.add(it);
    return it;
  };

  const fail = (words, message, stack = place()) => {
    if (message instanceof Error) throw message;
    throw thrown(message === undefined ? words : `${message}: ${words}`, stack);
  };

  const isIt = (error, wanted) => {
    if (wanted instanceof RegExp) return wanted.test(String(error));
    if (isFunction(wanted)) {
      if (wanted.prototype !== undefined && error instanceof wanted) return true;
      return !Object.prototype.isPrototypeOf.call(Error, wanted) && wanted !== Error && wanted(error) === true;
    }
    const fits = (key) => (wanted[key] instanceof RegExp && typeof error?.[key] === "string" ? wanted[key].test(error[key]) : isSame(error?.[key], wanted[key]));
    return [...inside(wanted), ...(wanted instanceof Error ? ["name", "message"] : [])].every(fits);
  };

  const assert = {
    ok(value, message) {
      if (!value) fail(`got ${shown(value)}, which isn't true`, message);
    },
    equal(one, other, message) {
      if (!Object.is(one, other)) fail(`got ${shown(one)}, not ${shown(other)}`, message);
    },
    deepEqual(one, other, message) {
      const its = differs(one, other);
      if (its) fail(`got ${shown(its.one)}, not ${shown(its.other)}${its.at && `, at ${its.at}`}`, message);
    },
    match(text, wanted, message) {
      if (typeof text !== "string") fail(`got ${shown(text)}, which isn't text`, message);
      if (!wanted.test(text)) fail(`got ${shown(text)}, which doesn't match ${wanted}`, message);
    },
    rejects(its, wanted, message) {
      const stack = place();
      const [fits, words] = typeof wanted === "string" ? [undefined, wanted] : [wanted, message];
      const isEmpty = isObject(fits) && !(fits instanceof RegExp) && !(fits instanceof Error) && !inside(fits).length;
      if (isEmpty) return waits(Promise.reject(thrown("rejects can't look for {}, which fits any error", stack)));
      const run = async () => {
        let started;
        try {
          started = isFunction(its) ? its() : its;
        } catch (error) {
          throw { isThrown: true, error };
        }
        if (!isFunction(started?.then)) throw { isThrown: true, error: thrown(`rejects needs a promise, and got ${shown(started)}`, stack) };
        await started;
      };
      const ended = run().then(
        () => ({ fine: true }),
        (error) => (error?.isThrown ? Promise.reject(error.error) : { error }),
      );
      const checked = ended.then(({ fine, error }) => {
        if (fine) fail("it worked, and should have failed", words, stack);
        if (fits !== undefined && !isIt(error, fits)) fail(`it failed with ${shown(error)}, and not ${shown(fits)}`, words, stack);
      });
      return waits(checked);
    },
  };

  const asked = async (what, given, stack) => {
    const answers = given?.account?.responses;
    const has_a_function = isFunction(answers);
    const goesOn = (needs) => ({
      does: "goes_on",
      answers: Object.fromEntries(
        needs.map(({ id, url, method, body, pages }) => [id, answers(url, { method, body, ...(pages !== undefined ? { pages } : {}) }) ?? null]),
      ),
    });
    let now = { ...what, given, has_a_function };
    for (;;) {
      const its = await wants(now).catch((error) => {
        throw thrown(error.message, stack);
      });
      if (its.missing) {
        missing ??= thrown(its.missing, stack);
        throw missing;
      }
      if (!its.needs) return its;
      now = goesOn(its.needs);
    }
  };

  let last = Promise.resolve();
  const asks = (...what) => {
    going += 1;
    const its = last.then(() => asked(...what)).finally(() => (going -= 1));
    last = its.catch(() => {});
    return its;
  };

  const named = (it, names) => {
    if (!names || it === undefined) return it;
    const back = (words) => Object.entries(names).reduce((words, [real, word]) => words.replaceAll(real, word), words);
    return JSON.parse(JSON.stringify(it), (_, its) => (typeof its === "string" ? back(its) : its));
  };

  const checkParam = (value, stack) => {
    if (value === null) return null;
    if (typeof value === "string") return value;
    if (typeof value === "number") {
      if (!Number.isFinite(value)) throw thrown("SQL parameters must be finite numbers", stack);
      if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
        throw thrown("SQL integer parameter is outside JavaScript's safe integer range", stack);
      }
      return value;
    }
    throw thrown("SQL parameters can only be null, finite numbers, or strings", stack);
  };

  const checkParams = (params, stack) => {
    const list = params === undefined ? [] : params;
    if (!Array.isArray(list)) throw thrown("SQL params must be an array", stack);
    return list.map((value) => checkParam(value, stack));
  };

  const checkStatements = (statements, stack) => {
    if (!Array.isArray(statements)) throw thrown("db.batch expects an array of statements", stack);
    return statements.map((item) => {
      if (!item || typeof item !== "object" || typeof item.sql !== "string") {
        throw thrown("each batch statement needs a sql string", stack);
      }
      return { sql: item.sql, params: checkParams(item.params, stack) };
    });
  };

  const makeDb = (id, initialVersion) => {
    let version = initialVersion;
    return {
      [DB_ID]: id,
      get version() {
        return version;
      },
      query: (sql, params) => {
        const stack = place();
        return waits(Promise.resolve().then(() => {
          if (typeof sql !== "string") throw thrown("db.query expects a SQL string", stack);
          return asks({ does: "db_query", id, sql, params: checkParams(params, stack) }, undefined, stack);
        }));
      },
      exec: (sql, params) => {
        const stack = place();
        return waits(Promise.resolve().then(() => {
          if (typeof sql !== "string") throw thrown("db.exec expects a SQL string", stack);
          return asks({ does: "db_exec", id, sql, params: checkParams(params, stack) }, undefined, stack);
        }));
      },
      batch: (statements) => {
        const stack = place();
        return waits(Promise.resolve().then(() => asks({ does: "db_batch", id, statements: checkStatements(statements, stack) }, undefined, stack)));
      },
      migrate: (to) => {
        const stack = place();
        return waits(Promise.resolve().then(async () => {
          if (to !== undefined && (!Number.isInteger(to) || to < 0)) {
            throw thrown("db.migrate expects a non-negative step number", stack);
          }
          const res = await asks({ does: "db_migrate", id, to }, undefined, stack);
          version = res.version;
        }));
      },
    };
  };

  const db = {
    open: (step) => {
      const stack = place();
      return waits(Promise.resolve().then(async () => {
        if (step !== undefined && (!Number.isInteger(step) || step < 0)) {
          throw thrown("db.open expects a non-negative step number", stack);
        }
        const res = await asks({ does: "db_open", step }, undefined, stack);
        return makeDb(res.id, res.version);
      }));
    },
  };

  const extractDb = (given, stack) => {
    if (!given || !Object.hasOwn(given, "db")) return { given, db_id: undefined };
    const { db: handle, ...rest } = given;
    if (handle === undefined) return { given: rest, db_id: undefined };
    const id = handle?.[DB_ID];
    if (typeof id !== "number") throw thrown("db must be a database opened with db.open()", stack);
    return { given: rest, db_id: id };
  };

  const draws = async (part, rawGiven, at, stack, effects = NOTHING, inheritedDb = undefined, page = undefined, reload = false) => {
    const { given, db_id } = inheritedDb !== undefined ? { given: rawGiven, db_id: inheritedDb } : extractDb(rawGiven, stack);
    const drew = await asks({ does: "draws", part, page, at, db: db_id, reload: Boolean(reload) }, given, stack);
    return tried({ part, page, given, at, effects, db_id, ...drew });
  };

  const rowsIn = ({ view, rows, total_ms, children = [] }) =>
    view === "rows" ? rows.map((row) => ({ row, total_ms })) : children.flatMap(rowsIn);

  const tried = (its) => {
    const { part, page, given, at, text, data, rows, effects, requests, names, db_id } = its;
    const goes = async (step, stack) => {
      const then = await asks({ does: "steps", part, page, at, data, step, db: db_id }, given, stack);
      if (!then.effects) return draws(part, given, then.opens, stack, NOTHING, db_id, page);
      const kind = KINDS.find((kind) => given[kind]);
      return draws(part, { [kind]: { ...given[kind], ...then.changes } }, at, stack, named(then.effects, then.names), db_id, page);
    };
    const steps = (step) => waits(goes(step, place()));
    const words = (it) => named(it, names);
    return {
      text: words(text),
      data: words(data),
      effects,
      requests: words(requests),
      row(title, which) {
        const all = rowsIn(data).map(({ row, total_ms }, at) => ({ row, total_ms, text: rows[at], title: words(row.title) }));
        const those = all.filter((it) => it.title === title);
        if (!those.length) fail(`there's no row called ${shown(title)}, only ${shown(all.map(({ title }) => title))}`);
        if (those.length > 1 && which === undefined) fail(`${those.length} rows are called ${shown(title)}: say which with row(${shown(title)}, 0)`);
        const it = those[which ?? 0] ?? fail(`only ${those.length} rows are called ${shown(title)}, and the first is 0`);
        const rowData = it.total_ms === undefined ? { view: "rows", rows: [it.row] } : { view: "rows", rows: [it.row], total_ms: it.total_ms };
        return tried({ ...its, text: it.text, data: rowData, rows: [it.text] });
      },
      open: (title) => steps({ open: title }),
      back: () => steps("back"),
      pick: (label, choice) => steps({ pick: { label, choice } }),
      search: (words) => steps({ search: words }),
      click: (label, { typed } = {}) => steps({ click: { label, typed } }),
    };
  };

  const renders = (part) => ({ at, ...given }) => waits(draws(part, given, at, place()));
  const glances = async (rawGiven, stack) => {
    if (rawGiven && Object.hasOwn(rawGiven, "thread")) {
      const { glance, names } = await asks({ does: "glance", part: "panel" }, rawGiven, stack);
      return named(glance, names) ?? undefined;
    }
    const { page, ...rest } = rawGiven ?? {};
    const { given, db_id } = extractDb(rest, stack);
    const { glance, names } = await asks({ does: "glance", part: "page", page, db: db_id }, given, stack);
    return named(glance, names) ?? undefined;
  };
  const widgets = async (step, stack) => {
    const { widget } = await asks({ does: "widget", step }, undefined, stack);
    return widget ?? undefined;
  };
  const render = {
    panel: renders("panel"),
    page: ({ at, page, reload, ...given }) => waits(draws("page", given, at, place(), NOTHING, undefined, page, Boolean(reload))),
    settings: (given) => waits(draws("settings", given, undefined, place())),
    glance: (given) => waits(glances(given, place())),
    widget: (step) => waits(widgets(step, place())),
  };

  const test = (name, run) => void tests.push({ name: String(name), run });

  const runs = async ({ run }) => {
    try {
      await run();
    } catch (error) {
      throw missing ?? error;
    }
    if (missing) throw missing;
    if (going || unwaited.size) throw new Error("it ended before what it tries or asserts was there: put await before each");
  };

  const drawsASample = async ({ part, page, but = {}, steps = [], at, actions = [] }) => {
    const entry = part === "page" && page ? samples.pages?.[page] : samples[part];
    const { thread, project, account } = entry;
    const about = Object.entries({ thread, project, account }).filter(([, its]) => its);
    const given = Object.fromEntries(about.map(([kind, its]) => [kind, { ...its, ...but }]));
    for (const action of actions) {
      const { changes } = await asks({ does: "runs", part, page, action }, given, "");
      for (const [kind, its] of Object.entries(given)) given[kind] = { ...its, ...changes };
    }
    let its = await draws(part, given, at, "", NOTHING, undefined, page);
    for (const [step, ...its_own] of steps) its = await its[step](...its_own);
    const { text, data } = its;
    return { text, data };
  };

  calls(async (its) => {
    if (its.call === "test") return runs(tests[its.at]);
    if (its.call === "sample") return drawsASample(its);
    if (its.call === "samples") return samples;
    return tests.map(({ name }) => name);
  });
  const load = (its) => (samples = its ?? {});
  Object.defineProperty(globalThis, "__load", { get: () => load, set: () => {} });
  globalThis.__test = { assert, db, render, test };
})();
