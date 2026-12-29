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
  column: (...children) => view("column")({ children: children.flat().filter(Boolean) }),
  heading: (text) => view("heading")({ text }),
  text: (text) => view("text")({ text }),
  quiet: (text) => view("quiet")({ text }),
  markdown: (text) => view("markdown")({ text: visible(text) }),
  facts: (facts, { code } = {}) => view("facts")({ rows: Object.entries(facts), ...(code ? { code } : {}) }),
  rows: (rows, { find } = {}) => view("rows")({ rows, find }),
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
  prompt: (label, text, { source, primary } = {}) => ({ label, prompt: { text, source }, primary }),
};
