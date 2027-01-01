export const extension = (it) => it;

const code = /(```[\s\S]*?(?:```|$)|`[^`\n]*`)/;
const unseen = /[\u{E0000}-\u{E007F}\u200B\u200C\u200E\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/gu;

const attribute = (tag, name) => new RegExp(`\\s${name}\\s*=\\s*["']([^"'<>]*)["']`, "i").exec(tag)?.[1].trim();

const picture = (tag) => {
  const from = attribute(tag, "src") ?? "";
  return /^https?:\/\/[^\s()]+$/.test(from) ? `[${attribute(tag, "alt")?.replace(/[[\]]/g, "") || "image"}](${from})` : "";
};

const bare = (text) =>
  text
    .replace(/<!--[\s\S]*?(?:-->|$)/g, "")
    .replace(/<img\s[^<>]*>/gi, picture)
    .replace(/<\/?[a-z][\w-]*(?:\s[^<>]*)?\/?>/gi, "")
    .replace(/<!--/g, "")
    .replace(/!\[([^\]]*)\]/g, (_, about) => `[${about.trim() || "image"}]`)
    .replace(/(\]\(\s*[^\s)]+)\s+(?:"[^"]*"|'[^']*'|\([^)]*\))\s*\)/g, "$1)")
    .replace(/^( {0,3})(\[[^\]]+\]:)/gm, "$1\\$2");

export const visible = (text) =>
  String(text ?? "")
    .replace(/\r\n?/g, "\n")
    .replace(unseen, "")
    .split(code)
    .map((part, at) => (at % 2 ? part.replaceAll("<!--", "<! --") : bare(part)))
    .join("")
    .replaceAll("<!--", "<! --")
    .trim();

const view = (kind) => (about) => ({ view: kind, ...about });

export const ui = {
  under: (up, view, { trail } = {}) => ({ ...view, up, trail }),
  search: ({ label, typed, open }, view) => ({ ...view, search: { label, typed, open } }),
  updated: (ms, view) => {
    if (!Number.isSafeInteger(ms) || ms < 0) {
      throw new Error("ui.updated expects a non-negative integer timestamp in milliseconds");
    }
    return { ...view, updated_ms: ms };
  },
  column: (...children) => {
    const flat = children.flat().filter(Boolean);
    for (const child of flat) {
      if (child && typeof child === "object" && "updated_ms" in child) {
        throw new Error("ui.updated only works on the top-level view, not inside a column");
      }
    }
    return view("column")({ children: flat });
  },
  heading: (text) => view("heading")({ text }),
  text: (text) => view("text")({ text }),
  quiet: (text) => view("quiet")({ text }),
  status: (label, { tone, detail } = {}) => view("status")({ label, tone, detail }),
  notice: (text, { tone, title } = {}) => view("notice")({ text, tone, title }),
  copy_field: (value, { label, open, primary } = {}) => view("copy_field")({ value, label, open, primary }),
  markdown: (text) => view("markdown")({ text: visible(text) }),
  facts: (facts, { code } = {}) => view("facts")({ rows: Object.entries(facts), ...(code ? { code } : {}) }),
  rows: (rows, { find, total_ms } = {}) => {
    if (total_ms !== undefined && (typeof total_ms !== "number" || !Number.isFinite(total_ms) || total_ms <= 0)) {
      throw new Error("ui.rows total_ms must be a finite number greater than 0");
    }
    let hasTiming = false;
    if (Array.isArray(rows)) {
      for (const row of rows) {
        if (row && row.timing !== undefined && row.timing !== null) {
          hasTiming = true;
          const { start_ms, duration_ms } = row.timing;
          if (
            typeof start_ms !== "number" ||
            !Number.isFinite(start_ms) ||
            start_ms < 0 ||
            typeof duration_ms !== "number" ||
            !Number.isFinite(duration_ms) ||
            duration_ms < 0
          ) {
            throw new Error("each row timing needs finite non-negative start_ms and duration_ms");
          }
        }
      }
    }
    if (hasTiming && total_ms === undefined) {
      throw new Error("ui.rows with row timing needs a positive total_ms");
    }
    return view("rows")({ rows, find, total_ms });
  },
  graph: (boxes) => view("graph")({ boxes }),
  html: ({ data = null, threads, text } = {}) => view("html")({ data, threads, text }),
  diff: (path, text) => view("diff")({ path, text }),
  code: (path, text, { line, saves } = {}) => view("code")({ path, text, line, saves }),
  file: (path) => view("file")({ path }),
  meter: (label, percent) => view("meter")({ label, percent }),
  shares: (shares) => view("shares")({ shares }),
  stats: (stats) => view("stats")({ stats }),
  chart: ({ label, labels, series, markers, unit } = {}) => {
    if (Array.isArray(series)) {
      for (const item of series) {
        if (item && Array.isArray(item.values)) {
          for (const value of item.values) {
            if (typeof value === "number" && !Number.isFinite(value)) {
              throw new Error("each series in ui.chart needs a finite non-negative number or null for every label");
            }
          }
        }
      }
    }
    return view("chart")({ label, labels, series, markers, unit });
  },
  table: (head, rows) => view("table")({ head, rows }),
  nothing: (title, text) => view("nothing")({ title, text }),
  pick: (label, choices, { chosen, does, none, create, detail } = {}) =>
    view("pick")({ label, choices, chosen, does, none, create, detail }),
  buttons: (...buttons) => view("buttons")({ buttons: buttons.flat().filter(Boolean) }),
  button: (label, does, { about, ...more } = {}) => ({ label, action: { does, about }, ...more }),
  link: (label, link) => ({ label, link }),
  copy: (label, copy, { primary } = {}) => ({ label, copy, primary }),
  prompt: (label, text, { source, primary } = {}) => ({ label, prompt: { text, source }, primary }),
  destination: (label, destination, { primary } = {}) => ({ label, destination, primary }),
  sign_in: (label, { primary } = {}) => ({ label, sign_in: true, primary }),
};
