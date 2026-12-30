import { afterAll, beforeAll, beforeEach, expect, it } from "vitest";
import { createHmac } from "node:crypto";
import { App, Browser, signedIn, startBoard, type Account, type TestBoard, WEBHOOK_SECRET } from "./harness.ts";

let board: TestBoard;
let ada: Account;
let stranger: Account;
let next = 1000;

beforeAll(async () => void (board = await startBoard()));
afterAll(() => board.stop());
beforeEach(() => {
  board.github.isDown = false;
  board.github.repositories[0]!.isInstalled = true;
  board.github.omitPermissions = false;
  ada = board.github.account(++next, `ada-${next}`, true);
  stranger = board.github.account(++next, `stranger-${next}`, false);
});

const mcp = (token?: string) =>
  fetch(`${board.url}/mcp`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "application/json, text/event-stream",
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "look", arguments: { repository: "acme/rocket" } } }),
  });

it("signs in someone who can push, and posts under their GitHub name", async () => {
  const { client, call } = await signedIn(board, ada);
  expect((await client.listTools()).tools.map((tool) => tool.name)).toEqual(["check_in", "look", "say"]);
  expect((await call("check_in", { branch: "main" })).text).toContain(`You are ${ada.login}:main on acme/rocket`);
});

const webhook = (body: object, secret = WEBHOOK_SECRET) => {
  const text = JSON.stringify(body);
  const signature = `sha256=${createHmac("sha256", secret).update(text).digest("hex")}`;
  return fetch(`${board.url}/webhook`, { method: "POST", body: text, headers: { "X-GitHub-Event": "github_app_authorization", "X-Hub-Signature-256": signature } });
};
const tokensOf = (account: Account) => [...board.github.tokens.values()].filter((owner) => owner === account).length;

it("asks GitHub for no permissions, with PKCE and a state", async () => {
  await signedIn(board, ada);
  const asked = board.github.authorizations.at(-1)!.searchParams;
  expect(asked.has("scope")).toBe(false);
  expect(asked.get("code_challenge_method")).toBe("S256");
  expect(asked.get("state")!.length).toBeGreaterThan(30);
});

it("signs in anyone, and refuses a project they can't push to like one that isn't there", async () => {
  const { call } = await signedIn(board, stranger);
  const refused = await call("look");
  expect(refused.isError).toBe(true);
  expect(refused.text).toContain("isn't on gboards, or the GitHub account you're signed in with can't push to it");
  expect((await call("look", { repository: "acme/nowhere" })).text).toBe(refused.text);
});

it("lets nobody in when GitHub doesn't say who can push", async () => {
  board.github.omitPermissions = true;
  expect((await (await signedIn(board, ada)).call("look")).isError).toBe(true);
});

it("answers a missing or made-up token with where to sign in", async () => {
  for (const response of [await mcp(), await mcp("1:2:3"), await mcp("gho_something")]) {
    expect(response.status).toBe(401);
    expect(response.headers.get("WWW-Authenticate")).toContain("/.well-known/oauth-protected-resource/mcp");
  }
});

it("doesn't accept GitHub's tokens as its own", async () => {
  await signedIn(board, ada);
  board.github.tokens.set("gho_real", ada);
  expect((await mcp("gho_real")).status).toBe(401);
  expect((await mcp([...board.github.appTokens][0])).status).toBe(401);
});

it("shuts out someone at the next check once they can't push anymore", async () => {
  const { call } = await signedIn(board, ada);
  expect((await call("look")).isError).toBe(false);
  ada.canPush = false;
  await board.recheckNow();
  const refused = await call("look");
  expect(refused.isError).toBe(true);
  expect(refused.text).toContain("can't push to it");
});

it("ends every app's sign-in when the person revokes the board at GitHub", async () => {
  const { app } = await signedIn(board, ada);
  const other = await signedIn(board, stranger = board.github.account(++next, `eve-${next}`, true));
  expect((await webhook({ action: "revoked", sender: { id: ada.id } })).status).toBe(204);
  const { access_token, refresh_token } = app.saved;
  expect((await mcp(access_token)).status).toBe(401);
  const refreshed = await fetch(`${board.url}/token`, {
    method: "POST",
    body: new URLSearchParams({ grant_type: "refresh_token", refresh_token, client_id: app.information.client_id }),
  });
  expect(refreshed.status).toBe(400);
  expect((await other.call("look")).isError).toBe(false);
  expect((await (await signedIn(board, ada)).call("look")).isError).toBe(false);
});

it("believes only GitHub's own word that someone revoked it", async () => {
  const { call } = await signedIn(board, ada);
  expect((await webhook({ action: "revoked", sender: { id: ada.id } }, "guessed")).status).toBe(401);
  expect((await fetch(`${board.url}/webhook`, { method: "POST", body: "{}" })).status).toBe(401);
  expect((await call("look")).isError).toBe(false);
});

it("lets nobody in where its app isn't installed, and says where to add it", async () => {
  const { call } = await signedIn(board, ada);
  expect((await call("look")).isError).toBe(false);
  board.github.uninstall();
  await board.recheckNow();
  expect((await call("look")).text).toContain("https://github.com/apps/gboards-test/installations/new");
});

it("counts only write and admin as being able to push", async () => {
  for (const [permission, isRefused] of [["admin", false], ["write", false], ["read", true], ["none", true], ["owner", true]] as const) {
    const person = board.github.account(++next, `eve-${next}`, false);
    person.permission = permission;
    expect((await (await signedIn(board, person)).call("look")).isError).toBe(isRefused);
  }
});

it("doesn't mistake whoever took over a GitHub name for the person", async () => {
  const { call } = await signedIn(board, ada);
  ada.canPush = false;
  const heir = board.github.account(++next, ada.login, true);
  board.github.accounts.splice(board.github.accounts.indexOf(heir), 1);
  board.github.accounts.unshift(heir);
  await board.recheckNow();
  expect((await call("look")).isError).toBe(true);
});

it("lets nobody in on an old check while GitHub is down", async () => {
  const { call } = await signedIn(board, ada);
  await board.recheckNow();
  board.github.isDown = true;
  const refused = await call("look");
  expect(refused.isError).toBe(true);
  expect(refused.text).toContain("GitHub isn't answering");
  board.github.isDown = false;
  expect((await call("look")).isError).toBe(false);
});

it("gives whoever takes over a repository's name an empty board", async () => {
  const other = await startBoard();
  try {
    const old = other.github.repositories[0]!;
    const eve = await signedIn(other, other.github.account(1, "eve", true));
    await eve.call("say", { branch: "main", text: "Ours" });
    old.name = "acme/rocket-old";
    other.github.add(43, "acme/rocket");
    const heir = other.github.account(2, "heir", true);
    heir.pushesOnlyTo = ["acme/rocket"];
    const { call } = await signedIn(other, heir);
    expect((await call("look")).isError).toBe(false);
    expect((await call("look")).text).not.toContain("Ours");
    expect((await call("look", { repository: "acme/rocket-old" })).isError).toBe(true);
  } finally {
    await other.stop();
  }
});

it("goes on when the repository gets a new name", async () => {
  const other = await startBoard();
  try {
    const { call } = await signedIn(other, other.github.account(1, "eve", true));
    await call("say", { branch: "main", text: "Still here" });
    Object.assign(other.github.repositories[0]!, { oldName: "acme/rocket", name: "acme/comet" });
    other.github.appTokens.clear();
    await other.recheckNow();
    expect((await call("look")).text).toContain("Still here");
    const { call: later } = await signedIn(other, other.github.account(2, "fay", true));
    for (const repository of ["acme/rocket", "acme/comet"]) expect((await later("look", { repository })).text).toContain("Still here");
  } finally {
    await other.stop();
  }
});

it("signs a person out of every app, and nobody else, on the sign-out page", async () => {
  const apps = [await signedIn(board, ada), await signedIn(board, ada)];
  const other = await signedIn(board, board.github.account(++next, `fay-${next}`, true));
  const browser = new Browser(board, ada);
  expect((await browser.post("/sign-out", {}, "https://evil.example")).status).toBe(403);
  const page = await browser.request(browser.approveAtGitHub(await browser.post("/sign-out", {})));
  expect(await page.text()).toContain(`as ${ada.login} has to sign in again`);
  for (const { app } of apps) expect((await mcp(app.saved.access_token)).status).toBe(401);
  expect((await other.call("look")).isError).toBe(false);
});

it("keeps a sign-in's purpose and browser", async () => {
  const { call } = await signedIn(board, ada);
  const browser = new Browser(board, ada);
  const back = browser.approveAtGitHub(await browser.post("/sign-out", {}));
  expect((await new Browser(board, ada).request(back)).status).toBe(400);
  back.searchParams.set("state", back.searchParams.get("state")!.replace("signout.", "page."));
  expect((await browser.request(back)).status).toBe(400);
  expect((await call("look")).isError).toBe(false);
});

it("reads no endless webhook", async () => {
  const response = await fetch(`${board.url}/webhook`, { method: "POST", body: "x".repeat(1_500_000) });
  expect(response.status).toBe(413);
});

it("follows a new GitHub name by the account's number", async () => {
  const { call } = await signedIn(board, ada);
  await call("check_in", { branch: "renamed" });
  ada.login = `lovelace-${ada.id}`;
  await board.recheckNow();
  expect((await call("check_in", { branch: "renamed" })).text).toContain(`You are ${ada.login}:renamed`);
});

it("refuses GitHub's answer in a browser that didn't ask for it", async () => {
  const victim = new Browser(board, ada);
  const attacker = new Browser(board, stranger);
  const back = attacker.approveAtGitHub(await attacker.consent(await new App(board).startSignIn()));
  expect((await victim.request(back)).status).toBe(400);
});

it("refuses GitHub's answer a second time", async () => {
  const browser = new Browser(board, ada);
  const back = browser.approveAtGitHub(await browser.consent(await new App(board).startSignIn()));
  expect((await browser.request(back)).status).toBe(302);
  expect((await browser.request(back)).status).toBe(400);
});

it("goes to GitHub only after a click on its own page, in the same browser", async () => {
  const url = await new App(board).startSignIn();
  const page = await new Browser(board, ada).request(url);
  expect(page.status).toBe(200);
  expect(page.headers.get("X-Frame-Options")).toBe("DENY");
  const handle = /name="handle" value="([^"]+)"/.exec(await page.text())![1]!;
  const other = await new Browser(board, ada).post("/authorize", { handle, decision: "approve" });
  expect(other.status).toBe(400);
});

it("sends a cancel back to the app", async () => {
  const response = await new Browser(board, ada).consent(await new App(board).startSignIn(), "deny");
  expect(new URL(response.headers.get("Location")!).searchParams.get("error")).toBe("access_denied");
});

it("shows an app's name as text, whatever is in it", async () => {
  const app = new App(board);
  (app.clientMetadata as any).client_name = "<script>alert(1)</script>";
  const page = await (await new Browser(board, ada).request(await app.startSignIn())).text();
  expect(page).not.toContain("<script>");
});

it("sends a code only to an address the app registered", async () => {
  const url = await new App(board).startSignIn();
  url.searchParams.set("redirect_uri", "https://evil.example/callback");
  const response = await new Browser(board, ada).request(url);
  expect(response.status).toBe(400);
  expect(response.headers.has("Location")).toBe(false);
});

it("keeps no token readable in its storage, and none of GitHub's at all", async () => {
  const { app } = await signedIn(board, ada);
  expect(tokensOf(ada)).toBe(0);
  const kv = (await board.runtime.getKVNamespace("OAUTH_KV")) as any;
  let kept = JSON.stringify(await board.sql("SELECT * FROM people"));
  for (const { name } of (await kv.list()).keys) kept += name + (await kv.get(name));
  expect(kept).not.toMatch(/gh[os]_/);
  expect(kept.includes(app.saved.access_token)).toBe(false);
  expect(kept.includes(app.saved.refresh_token)).toBe(false);
});

it("limits strangers", async () => {
  const small = await startBoard(3);
  try {
    const statuses = [];
    for (let i = 0; i < 5; i++) statuses.push((await fetch(`${small.url}/`)).status);
    expect(statuses).toContain(429);
  } finally {
    await small.stop();
  }
});

it("lets a pusher invite someone, and take it back at once", async () => {
  const browser = new Browser(board, ada);
  const page = await browser.openGuests();
  expect(await page.text()).toContain("Nobody's invited");
  expect((await browser.post("/acme/rocket/guests", { add: stranger.login })).status).toBe(303);
  await new Browser(board, stranger).join();
  const guest = await signedIn(board, stranger);
  expect((await guest.call("look")).isError).toBe(false);
  await browser.post("/acme/rocket/guests", { remove: String(stranger.id) });
  expect((await guest.call("look")).isError).toBe(true);
});

it("ends an invitation after its 30 days", async () => {
  await (await signedIn(board, ada)).call("look");
  await board.sql("INSERT INTO guests (id, login, added_by, added_by_login, until, accepted) VALUES (?, ?, ?, 'ada', ?, 1)", stranger.id, stranger.login, ada.id, Date.now() + 60_000);
  const guest = await signedIn(board, stranger);
  expect((await guest.call("look")).isError).toBe(false);
  await board.sql("UPDATE guests SET until = 1 WHERE id = ?", stranger.id);
  expect((await guest.call("look")).isError).toBe(true);
});

it("lets neither guests nor strangers invite", async () => {
  expect((await new Browser(board, stranger).openGuests()).status).toBe(404);
  await (await signedIn(board, ada)).call("look");
  await board.sql("INSERT INTO guests (id, login, added_by, added_by_login, until, accepted) VALUES (?, ?, ?, 'ada', ?, 1)", stranger.id, stranger.login, ada.id, Date.now() + 60_000);
  expect((await new Browser(board, stranger).openGuests()).status).toBe(403);
});

it("refuses an invitation sent from another site or without a session", async () => {
  const browser = new Browser(board, ada);
  await browser.openGuests();
  expect((await browser.post("/acme/rocket/guests", { add: stranger.login }, "https://evil.example")).status).toBe(403);
  await new Browser(board, ada).post("/acme/rocket/guests", { add: stranger.login });
  expect(await board.sql("SELECT * FROM guests WHERE id = ?", stranger.id)).toEqual([]);
});

it("lets a person use several apps at once", async () => {
  const both = await Promise.all([signedIn(board, ada), signedIn(board, ada)]);
  await new Browser(board, ada).openGuests();
  await board.recheckNow();
  for (const { call } of both) expect((await call("look")).isError).toBe(false);
});

it("remembers nobody on a board that refused them", async () => {
  await (await signedIn(board, stranger)).call("look");
  expect(tokensOf(stranger)).toBe(0);
  expect(await board.sql("SELECT * FROM people WHERE id = ?", stranger.id)).toEqual([]);
  const { call } = await signedIn(board, ada);
  expect((await call("say", { branch: "main", text: "Hi", to: stranger.login })).isError).toBe(true);
});

it("doesn't let someone who can't push anymore invite, even with the page still open", async () => {
  const browser = new Browser(board, ada);
  await browser.openGuests();
  ada.canPush = false;
  await browser.post("/acme/rocket/guests", { add: stranger.login });
  expect(await board.sql("SELECT * FROM guests WHERE id = ?", stranger.id)).toEqual([]);
});

it("shuts out the guests of someone who can't push anymore, though they never came back", async () => {
  const browser = new Browser(board, ada);
  await browser.openGuests();
  await browser.post("/acme/rocket/guests", { add: stranger.login });
  await new Browser(board, stranger).join();
  const guest = await signedIn(board, stranger);
  expect((await guest.call("look")).isError).toBe(false);
  ada.canPush = false;
  await board.recheckNow();
  expect((await guest.call("look")).isError).toBe(true);
});

it("asks GitHub no more about someone it just refused", async () => {
  const { call } = await signedIn(board, ada);
  ada.canPush = false;
  await board.recheckNow();
  await call("look");
  const before = board.github.requests.length;
  for (let i = 0; i < 5; i++) expect((await call("look")).isError).toBe(true);
  expect(board.github.requests.length).toBe(before);
});

it("lets the browser say that an invitation came from its own page", async () => {
  const page = await new Browser(board, ada).openGuests();
  expect(page.headers.get("Referrer-Policy")).toBe("same-origin");
});

it("doesn't let a slow old answer undo a newer one", async () => {
  const { call } = await signedIn(board, ada);
  const browser = new Browser(board, ada);
  await browser.openGuests();
  let release = () => {};
  board.github.holdNextPermission = new Promise((resolve) => (release = resolve));
  const slow = browser.post("/acme/rocket/guests", { add: stranger.login });
  while (board.github.holdNextPermission) await new Promise((resolve) => setTimeout(resolve, 5));
  ada.canPush = false;
  await browser.post("/acme/rocket/guests", { add: stranger.login });
  release();
  await slow;
  expect(await board.sql("SELECT * FROM guests WHERE id = ?", stranger.id)).toEqual([]);
  expect((await call("look")).isError).toBe(true);
});

it("lets no sign-in that began before a sign-out finish after it", async () => {
  await signedIn(board, ada);
  const browser = new Browser(board, ada);
  const back = browser.approveAtGitHub(await browser.request(`${board.url}/sign-in`));
  const answer = board.github.answer.bind(board.github);
  board.github.answer = async (request: any) => {
    if (request.url.endsWith("/token") && request.method === "DELETE") await webhook({ action: "revoked", sender: { id: ada.id } });
    return answer(request);
  };
  try {
    expect((await browser.request(back)).status).toBe(400);
    expect(browser.cookies.has("__Host-gboards")).toBe(false);
  } finally {
    board.github.answer = answer;
  }
  expect((await (await signedIn(board, ada)).call("look")).isError).toBe(false);
});
