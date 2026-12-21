const said = (html) => html.replace(/<code>(.*?)<\/code>/g, "`$1`").replace(/<a href=['"](.*?)['"]>(.*?)<\/a>/g, "[$2]($1)");
const line = ({ name, from, to, at, text, say, do: does, needs, href }) => {
  const who = typeof from === "string" ? `${from} → ${to}` : at ?? (href ? `[${name}](${href})` : name);
  const what = [text ?? say ?? does, needs && `Needs ${needs}`].filter(Boolean).join(". ");
  return said(what ? `**${who}:** ${what}` : `**${who}**`);
};
const value = (props, name) => {
  const found = props.match(new RegExp(`^  ${name}=(?:"([^"]*)"|\\{([\\s\\S]*?)\\})$`, "m"));
  return found?.[1] ?? (found && new Function(`return ${found[2]}`)());
};

function drawing(_, props) {
  const stops = value(props, "stops");
  const steps = stops ?? value(props, "steps") ?? [];
  const turns = value(props, "turns") ?? [];
  const main = steps.map((it, at) => `${at + 1}. ${line(it)}`);
  const other = [...turns, ...(value(props, "choices") ?? [])].map((it) => `- ${it.from >= 0 ? `After step ${it.from + 1}, or else: ` : ""}${line({ ...it, from: undefined, to: undefined })}${it.to >= 0 ? `. Then step ${it.to + 1}` : ""}`);
  return [main.join("\n"), other.join("\n"), said(value(props, "caption") ?? "")].filter(Boolean).join("\n\n");
}

export const plain = ({ title, description }, body) => {
  const parts = body.split(/^(```[\s\S]*?^```)$/m);
  const text = parts.map((part, at) =>
    at % 2
      ? part
      : part
          .replace(/^import .*\n/gm, "")
          .replace(/^<Plate .*\/>$/gm, "")
          .replace(/^<May .*title="(.*)">$/gm, "**$1**")
          .replace(/<a id="[^"]*" \/>/g, "")
          .replace(/^<(?:Route|Seq|Choose)\n([\s\S]*?)\n\/>$/gm, drawing)
          .replace(/^<\/?(?:[A-Z]|div).*>$/gm, "")
          .replace(/\]\(\//g, "](https://meh.tools/"),
  );
  return `# ${title}\n\n${description}\n\n${text.join("").trim()}\n`.replace(/\n{3,}/g, "\n\n");
};
