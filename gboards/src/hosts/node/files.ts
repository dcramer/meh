import { readdirSync, readFileSync } from "node:fs";
import { extname, join } from "node:path";

const TYPES: Record<string, string> = { ".css": "text/css; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".svg": "image/svg+xml", ".ico": "image/x-icon" };
const HEADERS = "_headers";

export type PublicFiles = Map<string, { body: Buffer; headers: Record<string, string> }>;

export function readPublicFiles(folder: string): PublicFiles {
  const [, ...lines] = readFileSync(join(folder, HEADERS), "utf8").trim().split("\n");
  const shared = Object.fromEntries(lines.map((line) => line.trim().split(": ") as [string, string]));
  return new Map(
    readdirSync(folder)
      .filter((name) => name !== HEADERS)
      .map((name) => {
        const type = TYPES[extname(name)];
        if (!type) throw new Error(`No content type for ${name}`);
        return [`/${name}`, { body: readFileSync(join(folder, name)), headers: { ...shared, "Content-Type": type, "Cache-Control": "public, max-age=0, must-revalidate" } }];
      }),
  );
}
