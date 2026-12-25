export type LineOf = "at" | "add" | "del" | "";

export function linesOf(text: string): { text: string; is: LineOf }[] {
  const lines = text.split("\n");
  const namesFiles = (i: number) => /^--- /.test(lines[i] ?? "") && /^\+\+\+ /.test(lines[i + 1] ?? "");
  return lines.map((line, i) => ({
    text: line,
    is: /^(?:@@|diff |index )/.test(line) || namesFiles(i) || namesFiles(i - 1) ? "at" : line[0] === "+" ? "add" : line[0] === "-" ? "del" : "",
  }));
}
