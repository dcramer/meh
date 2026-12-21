import { getEntry } from "astro:content";
import { plain } from "../../../docs/plain.js";

export async function GET() {
  const { data, body } = await getEntry("docs", "docs/extensions/building");
  return new Response(plain(data, body), { headers: { "content-type": "text/markdown; charset=utf-8" } });
}
