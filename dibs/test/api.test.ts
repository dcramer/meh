import { createHash } from "node:crypto";
import { afterAll, beforeAll, expect, it } from "vitest";
import { type Account, Browser, signedIn, startBoard, type TestBoard } from "./harness.ts";

const BACK = "http://127.0.0.1:41999/auth/callback";
const VERIFIER = "a-verifier-that-is-long-enough-for-the-rules-of-pkce";

let board: TestBoard;
let ada: Account;
let bob: Account;
beforeAll(async () => {
  board = await startBoard();
  ada = board.github.account(1, "ada", true);
  bob = board.github.account(2, "bob", true);
});
afterAll(() => board.stop());

const authorizeUrl = (back = BACK) => {
  const url = new URL("/authorize", board.url);
  const asked = { response_type: "code", client_id: "meh", redirect_uri: back, state: "s", code_challenge_method: "S256", code_challenge: createHash("sha256").update(VERIFIER).digest("base64url") };
  for (const [name, value] of Object.entries(asked)) url.searchParams.set(name, value);
  return url;
};

async function mehOf(account: Account) {
  const back = new URL((await new Browser(board, account).signIn(authorizeUrl())).headers.get("Location")!);
  expect(back.href.startsWith(BACK)).toBe(true);
  const body = new URLSearchParams({ grant_type: "authorization_code", client_id: "meh", code: back.searchParams.get("code")!, redirect_uri: BACK, code_verifier: VERIFIER });
  const { access_token, refresh_token } = (await (await fetch(`${board.url}/token`, { method: "POST", body })).json()) as { access_token: string; refresh_token: string };
  const get = async (path: string, init: RequestInit = {}) => {
    const response = await fetch(board.url + path, { ...init, headers: { Authorization: `Bearer ${access_token}` } });
    return { status: response.status, json: response.status === 405 ? undefined : ((await response.json().catch(() => undefined)) as any) };
  };
  const renew = () => fetch(`${board.url}/token`, { method: "POST", body: new URLSearchParams({ grant_type: "refresh_token", client_id: "meh", refresh_token }) });
  return { get, renew, access_token };
}

it("lets meh sign in without registering, and only back to this computer", async () => {
  expect((await (await mehOf(ada)).renew()).status).toBe(200);
  for (const back of ["https://evil.example/auth/callback", "http://127.0.0.1:41999/other"]) {
    const response = await fetch(authorizeUrl(back), { redirect: "manual" });
    expect([response.status, response.headers.get("Location")]).toEqual([400, null]);
  }
});

it("keeps each meh signed in after another signs in, and after a cleanup", async () => {
  const [laptop, desktop] = [await mehOf(ada), await mehOf(ada)];
  await board.cleanUp();
  for (const { get, renew } of [laptop, desktop]) expect([(await get("/mcp/boards")).status, (await renew()).status]).toEqual([200, 200]);
});

it("still answers tools at an address that ends with a slash", async () => {
  const { access_token } = await mehOf(ada);
  const body = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "toy", version: "1" } } });
  const headers = { Authorization: `Bearer ${access_token}`, "Content-Type": "application/json", Accept: "application/json, text/event-stream" };
  expect((await fetch(`${board.url}/mcp/`, { method: "POST", headers, body })).status).toBe(200);
});

it("shows a person's projects, what's on a board, and what was said to their agents", async () => {
  const [adas, bobs] = [await signedIn(board, ada), await signedIn(board, bob)];
  await adas.call("check_in", { branch: "tanks", doing: "Bigger tanks" });
  await bobs.call("say", { branch: "engine", text: "Which pump?", to: "ada:tanks" });
  const [meh, other] = [await mehOf(ada), await mehOf(bob)];
  expect((await meh.get("/mcp/boards")).json).toMatchObject({ login: "ada", hidden: 0, projects: [{ name: "acme/rocket", agents: 2, waiting: 1, waitingAt: expect.any(Number) }] });
  expect((await other.get("/mcp/boards")).json.projects).toMatchObject([{ waiting: 0, waitingAt: null }]);
  const { json } = await meh.get("/mcp/boards/acme/rocket");
  expect(json).toMatchObject({ repository: "acme/rocket", you: { login: "ada" }, threads: [{ awaitsYou: true, messages: [{ text: "Which pump?" }] }] });
  expect((await adas.call("check_in", { branch: "tanks" })).text).toContain("Which pump?");
  await adas.call("say", { branch: "tanks", text: "The red one", to: `t${json.threads[0].id}` });
  expect((await meh.get("/mcp/boards/acme/rocket")).json.threads[0].awaitsYou).toBe(false);
  expect((await other.get("/mcp/boards")).json.projects).toMatchObject([{ waiting: 1 }]);
  ada.login = "lovelace";
  await board.recheckNow();
  await adas.call("check_in", { branch: "tanks" });
  expect((await meh.get("/mcp/boards/acme/rocket")).json).toMatchObject({ you: { login: "lovelace" }, threads: [{ awaitsYou: false }] });
});

it("leaves out the oldest messages of a thread that's too long to send", async () => {
  const eve = board.github.account(5, "eve", true);
  const { call } = await signedIn(board, eve);
  await call("say", { branch: "long", text: "Is anyone on the paint?" });
  const meh = await mehOf(eve);
  const its = async () => (await meh.get("/mcp/boards/acme/rocket")).json.threads.find(({ messages }: any) => messages.at(-1).name === "eve:long");
  const { id } = await its();
  for (let at = 1; at <= 5; at++) await call("say", { branch: "long", text: `${at}${"é".repeat(3_900)}`, to: `t${id}` });
  const thread = await its();
  expect([thread.total, thread.messages.map(({ text }: any) => text[0])]).toEqual([6, ["3", "4", "5"]]);
});

it("counts what was said to a person whose agents aren't there", async () => {
  const [carol, dan] = [board.github.account(3, "carol", true), board.github.account(4, "dan", true)];
  const [carols, dans] = [await signedIn(board, carol), await signedIn(board, dan)];
  await dans.call("look");
  await carols.call("say", { branch: "fins", text: "Free to look at the fins?", to: "@dan" });
  expect((await (await mehOf(dan)).get("/mcp/boards")).json.projects).toMatchObject([{ waiting: 1 }]);
  expect((await (await mehOf(carol)).get("/mcp/boards")).json.projects).toMatchObject([{ waiting: 0 }]);
});

it("shows nothing to who isn't signed in or can't push, and changes nothing", async () => {
  expect((await fetch(`${board.url}/mcp/boards`)).status).toBe(401);
  const stranger = await mehOf(board.github.account(9, "stranger", false));
  expect((await stranger.get("/mcp/boards")).json).toMatchObject({ login: "stranger", projects: [] });
  const [closed, missing] = [await stranger.get("/mcp/boards/acme/rocket"), await stranger.get("/mcp/boards/acme/missing")];
  expect([closed.status, closed]).toEqual([404, missing]);
  const meh = await mehOf(ada);
  expect([(await meh.get("/mcp/boards/acme/missing")).status, (await meh.get("/mcp/boards/acme")).status, (await meh.get("/mcp/boards", { method: "POST" })).status]).toEqual([404, 404, 405]);
});
