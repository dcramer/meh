import { STATUS_OF_REFUSAL } from "./access.ts";
import { type Env, installUrl, type Person } from "./env.ts";
import { listProjects } from "./projects.ts";
import { repositoryName } from "./text.ts";
import type { BoardView } from "./view.ts";

const LARGEST_THREAD = 30_000;

export const API = "/mcp/boards";

const answer = (status: number, body: unknown) => Response.json(body, { status, headers: { "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" } });
const refuse = (reason: keyof typeof STATUS_OF_REFUSAL) => {
  const status = STATUS_OF_REFUSAL[reason];
  return answer(status, { error: status === 404 ? "not_found" : reason });
};

function newest(messages: BoardView["threads"][number]["messages"]) {
  let left = LARGEST_THREAD;
  const from = messages.findLastIndex(({ text }) => (left -= Buffer.byteLength(text)) < 0) + 1;
  return messages.slice(Math.min(from, messages.length - 1));
}

export async function serveApi(request: Request, env: Env, person: Person): Promise<Response> {
  if (request.method !== "GET") return new Response(null, { status: 405, headers: { Allow: "GET" } });
  const asked = /^\/mcp\/boards(?:\/([^/]+\/[^/]+))?$/.exec(new URL(request.url).pathname);
  if (!asked) return answer(404, { error: "not_found" });
  const [, name] = asked;
  const account = env.accountOf(person.id);
  if (!name) return answer(200, { login: await account.login(), installUrl: installUrl(env), ...(await listProjects(env, person.id)) });
  const found = repositoryName(name) === name ? await account.findRepository(name) : null;
  if (found === "unavailable") return refuse("github_unavailable");
  if (found === "too_often") return refuse("too_often");
  if (!found) return refuse("not_installed");
  const seen = await env.boardOf(found.id).view(person.id);
  if ("refused" in seen) return refuse(seen.refused);
  return answer(200, { ...seen.view, threads: seen.view.threads.map((thread) => ({ ...thread, messages: newest(thread.messages).map(({ canDelete, ...message }) => message) })) });
}
