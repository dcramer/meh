import { parse } from "parse5";

const attr = (node, name) => node.attrs?.find((a) => a.name === name)?.value;
const classes = (node) => new Set((attr(node, "class") ?? "").split(/\s+/).filter(Boolean));
const isEl = (node, tag) => node?.nodeName === tag;
const children = (node) => node?.childNodes ?? [];

function find(node, match) {
  if (!node) return null;
  if (match(node)) return node;
  for (const child of children(node)) {
    const found = find(child, match);
    if (found) return found;
  }
  return null;
}

function findAll(node, match, out = []) {
  if (!node) return out;
  if (match(node)) out.push(node);
  for (const child of children(node)) findAll(child, match, out);
  return out;
}

function rawText(node) {
  if (!node) return "";
  if (node.nodeName === "#text") return node.value;
  return children(node).map(rawText).join("");
}

const SKIP = new Set(["script", "style", "template", "svg", "canvas", "button", "link", "noscript", "nav"]);

function isSkipped(node) {
  if (!node?.tagName) return false;
  if (SKIP.has(node.tagName)) return true;
  if (attr(node, "aria-hidden") === "true") return true;
  const cls = classes(node);
  if (cls.has("copy") || cls.has("sl-anchor-link") || cls.has("dark:sl-hidden")) return true;
  return false;
}

const collapse = (text) => text.replace(/\s+/g, " ");

function resolveHref(href, origin) {
  if (!href) return "";
  if (href.startsWith("/")) return `${origin}${href}`;
  return href;
}

function inline(node, origin) {
  if (!node) return "";
  if (node.nodeName === "#text") return collapse(node.value);
  if (isSkipped(node)) return "";
  const tag = node.tagName;
  if (!tag) return children(node).map((c) => inline(c, origin)).join("");
  if (tag === "br") return "\n";
  if (tag === "img") {
    const alt = (attr(node, "alt") ?? "").trim();
    return alt;
  }
  if (tag === "code") {
    const code = rawText(node);
    const fence = code.includes("`") ? "``" : "`";
    const pad = code.startsWith("`") || code.endsWith("`") ? " " : "";
    return `${fence}${pad}${code}${pad}${fence}`;
  }
  const inner = children(node).map((c) => inline(c, origin)).join("");
  if (tag === "a") {
    const text = inner.trim();
    const href = resolveHref(attr(node, "href"), origin);
    if (!text) return "";
    return href ? `[${text}](${href})` : text;
  }
  if (tag === "strong" || tag === "b") {
    const text = inner.trim();
    if (!text) return "";
    const lead = inner.startsWith(" ") ? " " : "";
    const tail = inner.endsWith(" ") ? " " : "";
    return `${lead}**${text}**${tail}`;
  }
  if (tag === "em" || tag === "i") {
    const text = inner.trim();
    if (!text) return "";
    const lead = inner.startsWith(" ") ? " " : "";
    const tail = inner.endsWith(" ") ? " " : "";
    return `${lead}*${text}*${tail}`;
  }
  if (tag === "small") {
    const text = inner.trim();
    return text ? ` (${text})` : "";
  }
  return inner;
}

function inlineText(node, origin) {
  let out = "";
  let prevBold = false;
  for (const c of children(node)) {
    const piece = inline(c, origin);
    if (!piece) continue;
    if (prevBold && !out.endsWith(" ") && /^[A-Za-z0-9]/.test(piece)) out += " ";
    out += piece;
    prevBold = isEl(c, "strong") || isEl(c, "b");
  }
  return out
    .replace(/ *\n */g, "\n")
    .replace(/[ \t]{2,}/g, " ")
    .trim();
}

function codeBlock(node) {
  const pre = isEl(node, "pre") ? node : find(node, (n) => isEl(n, "pre"));
  if (!pre) return "";
  const rawLang = attr(pre, "data-language") ?? "";
  const lang = rawLang === "plaintext" || rawLang === "text" ? "" : rawLang;
  const ecLines = findAll(pre, (n) => n.tagName === "div" && classes(n).has("ec-line"));
  const text = ecLines.length
    ? ecLines.map((line) => rawText(find(line, (n) => classes(n).has("code")) ?? line)).join("\n")
    : rawText(pre).replace(/\n$/, "");
  const fence = text.includes("```") ? "````" : "```";
  return `${fence}${lang}\n${text}\n${fence}`;
}

function tableBlock(node, origin) {
  const rows = findAll(node, (n) => isEl(n, "tr")).map((tr) =>
    children(tr)
      .filter((c) => isEl(c, "th") || isEl(c, "td"))
      .map((cell) => inlineText(cell, origin).replace(/\|/g, "\\|").replace(/\n+/g, " ")),
  );
  if (!rows.length) return "";
  const width = Math.max(...rows.map((r) => r.length));
  if (!width) return "";
  const pad = (row) => Array.from({ length: width }, (_, i) => row[i] ?? "");
  const thead = find(node, (n) => isEl(n, "thead"));
  const hasHeader = thead && findAll(thead, (n) => isEl(n, "th")).some((th) => inlineText(th, origin));
  const head = hasHeader ? pad(rows[0]) : Array.from({ length: width }, () => "");
  const body = (hasHeader ? rows.slice(1) : rows).map(pad);
  const fmt = (row) => `| ${row.join(" | ")} |`;
  const sep = `| ${Array.from({ length: width }, () => "---").join(" | ")} |`;
  return [fmt(head), sep, ...body.map(fmt)].join("\n");
}

function listBlock(node, origin, ordered, depth = 0) {
  const items = children(node).filter((c) => isEl(c, "li"));
  const indent = "  ".repeat(depth);
  return items
    .map((li, i) => {
      const marker = ordered ? `${i + 1}. ` : "- ";
      const parts = [];
      const inlineBuf = [];
      const flushInline = () => {
        const text = inlineBuf
          .join("")
          .replace(/[ \t]{2,}/g, " ")
          .trim();
        inlineBuf.length = 0;
        if (text) parts.push(text);
      };
      for (const child of children(li)) {
        if (isSkipped(child)) continue;
        if (isEl(child, "ul") || isEl(child, "ol")) {
          flushInline();
          const nested = listBlock(child, origin, isEl(child, "ol"), depth + 1);
          if (nested) parts.push(nested);
        } else if (isEl(child, "p") || isEl(child, "div") || isEl(child, "figure")) {
          flushInline();
          const b = blocks(child, origin);
          if (b) parts.push(b);
        } else {
          inlineBuf.push(inline(child, origin));
        }
      }
      flushInline();
      const first = parts.shift() ?? "";
      const rest = parts.map((p) =>
        p
          .split("\n")
          .map((l) => (l.startsWith("  ".repeat(depth + 1)) ? l : `${indent}  ${l}`))
          .join("\n"),
      );
      return [`${indent}${marker}${first}`, ...rest].filter(Boolean).join("\n");
    })
    .filter(Boolean)
    .join("\n");
}

function quote(text) {
  return text
    .split("\n")
    .map((line) => (line ? `> ${line}` : ">"))
    .join("\n");
}

function blocks(node, origin) {
  if (!node) return "";
  if (node.nodeName === "#text") return collapse(node.value).trim();
  if (isSkipped(node)) return "";
  const tag = node.tagName;
  if (!tag) return children(node).map((c) => blocks(c, origin)).filter(Boolean).join("\n\n");
  const cls = classes(node);

  if (cls.has("expressive-code") || tag === "pre") return codeBlock(node);

  if (/^h[1-6]$/.test(tag)) {
    const level = Number(tag[1]);
    const text = inlineText(node, origin);
    return text ? `${"#".repeat(level)} ${text}` : "";
  }
  if (tag === "p") return inlineText(node, origin);
  if (tag === "hr") return "---";
  if (tag === "ul") return listBlock(node, origin, false);
  if (tag === "ol") return listBlock(node, origin, true);
  if (tag === "dl") {
    const groups = children(node).filter((c) => isEl(c, "div"));
    if (groups.length) {
      return groups
        .map((div) => {
          const dt = find(div, (n) => isEl(n, "dt"));
          const dd = find(div, (n) => isEl(n, "dd"));
          const term = dt ? inlineText(dt, origin) : "";
          const desc = dd ? inlineText(dd, origin) : "";
          return term && desc ? `- **${term}:** ${desc}` : term || desc;
        })
        .filter(Boolean)
        .join("\n");
    }
  }
  if (tag === "table") return tableBlock(node, origin);
  if (tag === "blockquote") {
    const inner = children(node).map((c) => blocks(c, origin)).filter(Boolean).join("\n\n");
    return inner ? quote(inner) : "";
  }
  if (tag === "aside") {
    const title = attr(node, "aria-label")?.trim();
    const inner = children(node).map((c) => blocks(c, origin)).filter(Boolean).join("\n\n");
    const combined = title ? `**${title}**\n\n${inner}` : inner;
    return combined ? quote(combined) : "";
  }
  if (tag === "figure") {
    if (cls.has("plate")) {
      const cap = find(node, (n) => isEl(n, "figcaption"));
      const labels = findAll(node, (n) => isEl(n, "p"));
      const parts = [
        ...labels.map((p) => inlineText(p, origin)).filter(Boolean),
        cap ? inlineText(cap, origin) : "",
      ].filter(Boolean);
      return parts.join("\n\n");
    }
    const parts = children(node).map((c) => blocks(c, origin)).filter(Boolean);
    return parts.join("\n\n");
  }
  if (tag === "figcaption") return inlineText(node, origin);
  if (tag === "picture") {
    const img = find(node, (n) => isEl(n, "img"));
    const alt = img ? (attr(img, "alt") ?? "").trim() : "";
    return alt ? `*[${alt}]*` : "";
  }

  const out = [];
  let inlineBuf = [];
  const flush = () => {
    const text = inlineBuf
      .join("")
      .replace(/[ \t]{2,}/g, " ")
      .trim();
    inlineBuf = [];
    if (text) out.push(text);
  };
  const BLOCK = new Set(["div", "section", "article", "header", "footer", "main", "nav", "aside", "figure", "figcaption", "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "table", "pre", "blockquote", "hr", "picture", "dl"]);
  for (const child of children(node)) {
    if (isSkipped(child)) continue;
    if (child.tagName && BLOCK.has(child.tagName)) {
      flush();
      const b = blocks(child, origin);
      if (b) out.push(b);
    } else {
      inlineBuf.push(inline(child, origin));
    }
  }
  flush();
  return out.join("\n\n");
}

export function htmlToMarkdown(html, { origin = "https://meh.tools" } = {}) {
  const doc = parse(html);
  const main = find(doc, (n) => isEl(n, "main"));
  if (!main) return "";
  const h1 = find(main, (n) => isEl(n, "h1"));
  const lead = find(main, (n) => isEl(n, "p") && classes(n).has("lead"));
  const content = find(main, (n) => classes(n).has("sl-markdown-content"));
  const title = h1 ? (attr(h1, "data-alone") ?? inlineText(h1, origin)) : "";
  const description = lead ? inlineText(lead, origin) : "";
  const body = content ? blocks(content, origin) : "";
  const parts = [title && `# ${title}`, description, body].filter(Boolean);
  return `${parts.join("\n\n").replace(/\n{3,}/g, "\n\n").trim()}\n`;
}

export function llmsTxt(groups, { origin = "https://meh.tools" } = {}) {
  const sections = groups.map(
    ({ label, pages }) =>
      `## ${label}\n\n${pages
        .map(({ title, mdPath, description }) => `- [${title}](${origin}${mdPath})${description ? `: ${description}` : ""}`)
        .join("\n")}`,
  );
  return `# meh\n\n> Your coding agents, on your own computers, in one app.\n\n${sections.join("\n\n")}\n`;
}
