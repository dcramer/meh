import { afterAll, beforeAll, beforeEach, expect, it } from "vitest";
import { type Account, Browser, signedIn, startBoard, type TestBoard } from "./harness.ts";

let board: TestBoard;
let ada: Account;
let bob: Account;
let next = 9000;

beforeAll(async () => {
  board = await startBoard();
  board.github.add(43, "acme/comet");
  board.github.add(44, "bob/diary", true);
  board.github.commits = [{ sha: "a".repeat(40), author: { login: "bob" }, commit: { message: "Public news", committer: { date: new Date().toISOString() } } }];
});
afterAll(() => board.stop());
beforeEach(() => {
  ada = board.github.account(++next, `ada-${next}`, false);
  bob = board.github.account(++next, `bob-${next}`, false);
  ada.pushesOnlyTo = ["acme/rocket", "acme/comet"];
  bob.pushesOnlyTo = ["acme/comet", "bob/diary"];
  board.github.isDown = false;
});

async function opened(account: Account, to = "") {
  const browser = new Browser(board, account);
  const back = await browser.request(browser.approveAtGitHub(await browser.request(`${board.url}/sign-in${to}`)));
  return { browser, back, read: async (path: string) => (await browser.request(board.url + path)).text() };
}

it("keeps projects apart, with one sign-in for all of them", async () => {
  const agent = await signedIn(board, ada);
  const other = await signedIn(board, bob);
  await agent.call("check_in", { repository: "acme/rocket", branch: "main", doing: "Rocket work" });
  await agent.call("say", { repository: "acme/rocket", branch: "main", text: "Rocket talk" });
  await agent.call("check_in", { repository: "acme/comet", branch: "main", doing: "Comet work" });
  const comet = (await other.call("look", { repository: "acme/comet" })).text;
  expect(comet).toContain("Comet work");
  expect(comet).not.toContain("Rocket");
  expect((await other.call("look", { repository: "acme/rocket" })).isError).toBe(true);
  expect((await other.call("look", { repository: "acme/rocket", about: "t1" })).text).not.toContain("Rocket talk");
});

it("shows each person their own projects", async () => {
  const agent = await signedIn(board, ada);
  await agent.call("check_in", { repository: "acme/comet", branch: "main" });
  const mine = await (await opened(ada)).read("/");
  expect(mine).toContain('href="/acme/rocket"');
  expect(mine).toContain('href="/acme/comet"');
  expect(mine).toContain(ada.login);
  expect(mine).not.toContain("diary");
  const theirs = await (await opened(bob)).read("/");
  expect(theirs).toContain('href="/bob/diary"');
  expect(theirs).not.toContain("rocket");
});

it("lists a project added later after another sign-in, and opens it before that", async () => {
  const { browser, read } = await opened(ada);
  board.github.add(++next, "acme/moon");
  ada.pushesOnlyTo!.push("acme/moon");
  expect(await read("/")).not.toContain("moon");
  expect(await read("/acme/moon")).toContain('"repository":"acme/moon"');
  expect(await read("/")).toContain("moon");
  await browser.request(browser.approveAtGitHub(await browser.request(`${board.url}/sign-in`)));
  expect(await read("/")).toContain("moon");
});

it("drops a project from the list once the person can't push to it", async () => {
  const { read } = await opened(ada);
  expect(await read("/")).toContain("comet");
  ada.pushesOnlyTo = ["acme/rocket"];
  await board.sqlOf("Board", 43, "UPDATE people SET checked_at = 0");
  expect(await read("/")).not.toContain("comet");
});

it("tells nobody else that a private repository exists", async () => {
  const { read } = await opened(ada);
  expect(await read("/bob/diary")).toBe((await read("/bob/nothing")).replaceAll("nothing", "diary"));
  const { call } = await signedIn(board, ada);
  expect(await call("look", { repository: "bob/diary" })).toEqual(await call("look", { repository: "bob/nothing" }));
});

it("works for a private repository, and says what it can't see", async () => {
  const { call } = await signedIn(board, bob);
  const { text, isError } = await call("check_in", { repository: "bob/diary", branch: "main", doing: "Writing" });
  expect(isError).toBe(false);
  expect(text).not.toContain("Public news");
  expect(text).not.toContain("GitHub isn't answering");
  expect((await call("look", { repository: "bob/diary", about: "#7" })).text).toContain("private");
  expect(await (await opened(bob)).read("/bob/diary")).toContain('"isPrivate":true');
});

it("understands how Git writes a repository, and refuses anything else", async () => {
  const { call } = await signedIn(board, ada);
  for (const repository of ["acme/rocket", "ACME/Rocket", "https://github.com/acme/rocket", "https://github.com/acme/rocket.git", "git@github.com:acme/rocket.git", "ssh://git@github.com/acme/rocket"])
    expect((await call("look", { repository })).isError).toBe(false);
  const before = board.github.requests.length;
  for (const repository of ["rocket", "../user", "acme/..", "acme/rocket/pulls", "acme/rocket?x", "https://gitlab.com/acme/rocket", "acme/%2e%2e"])
    expect((await call("look", { repository })).text).toContain("has to be the owner and name");
  expect(board.github.requests.length).toBe(before);
});

it("goes back to the project that was asked for, and nowhere else", async () => {
  expect((await opened(ada, "?to=/acme/rocket")).back.headers.get("Location")).toBe("/acme/rocket");
  for (const to of ["https://evil.example", "//evil.example", "/acme/rocket/../../x", "/a/b~c", "/a/b;c", "/\\evil.example/x"])
    expect((await opened(ada, `?to=${encodeURIComponent(to)}`)).back.headers.get("Location")).toBe("/");
});

it("lets a guest into one project once they join, and not the inviter's others", async () => {
  const guest = board.github.account(++next, `guest-${next}`, false);
  const { call } = await signedIn(board, guest);
  await (await opened(ada)).browser.post("/acme/comet/guests", { add: guest.login });
  const early = await call("say", { repository: "acme/comet", branch: "main", text: "Meant for someone else" });
  expect(early.isError).toBe(true);
  expect(early.text).toContain("didn't accept yet");
  expect(await board.sqlOf("Board", 43, "SELECT * FROM messages WHERE person = ?", guest.id)).toEqual([]);
  expect(await new Browser(board, guest).join("acme/comet")).toContain(`${ada.login} invited you to acme/comet`);
  expect((await call("look", { repository: "acme/comet" })).isError).toBe(false);
  expect((await call("look", { repository: "acme/rocket" })).isError).toBe(true);
});

it("joins nobody who wasn't invited, or from another site", async () => {
  const guest = board.github.account(++next, `guest-${next}`, false);
  await new Browser(board, guest).join("acme/comet");
  expect(await board.sqlOf("Board", 43, "SELECT * FROM guests WHERE id = ?", guest.id)).toEqual([]);
  await (await opened(ada)).browser.post("/acme/comet/guests", { add: guest.login });
  const { browser, read } = await opened(guest);
  expect((await browser.post("/acme/comet/join", {}, "https://evil.example")).status).toBe(403);
  expect(await read("/acme/comet")).toContain("invited you");
});

it("looks up only so many new names for one person", async () => {
  board.useOneServer();
  const { call } = await signedIn(board, ada);
  await call("look", { repository: "acme/rocket" });
  const before = board.github.requests.length;
  await Promise.all(Array.from({ length: 60 }, (_, at) => call("look", { repository: `made/up-${at}` })));
  expect(board.github.requests.length - before).toBeLessThanOrEqual(20);
  expect((await call("look", { repository: "acme/rocket" })).isError).toBe(false);
});

it("answers a stranger alike however often they ask, and checks them once", async () => {
  board.useOneServer();
  const { browser } = await opened(ada);
  const statuses = async (path: string) => new Set((await Promise.all(Array.from({ length: 58 }, () => browser.request(`${board.url}${path}/board.json`)))).map((response) => response.status));
  const before = board.github.requests.filter((request) => request.includes("/collaborators/")).length;
  expect(await statuses("/bob/diary")).toEqual(new Set([404]));
  expect(board.github.requests.filter((request) => request.includes("/collaborators/")).length - before).toBeLessThanOrEqual(1);
  expect(await statuses("/bob/nothing")).toEqual(new Set([404]));
  expect((await (await signedIn(board, bob)).call("look", { repository: "bob/diary" })).isError).toBe(false);
});

it("keeps the list when GitHub refuses or half answers", async () => {
  const { browser, read } = await opened(ada);
  expect(await read("/")).toContain("comet");
  const answer = board.github.answer.bind(board.github);
  board.github.answer = async (request: any) =>
    /access_tokens|\/user\/installations\/77/.test(request.url) ? { body: "{}", status: 403 } : answer(request);
  board.github.appTokens.clear();
  try {
    for (const id of [42, 43]) await board.sqlOf("Board", id, "UPDATE people SET checked_at = 0");
    expect(await read("/")).toContain("comet");
    await browser.request(browser.approveAtGitHub(await browser.request(`${board.url}/sign-in`)));
    expect(await read("/")).toContain("comet");
  } finally {
    board.github.answer = answer;
  }
  expect(await read("/acme/comet")).toContain('"repository":"acme/comet"');
});

it("still signs in when GitHub can't list the projects", async () => {
  const answer = board.github.answer.bind(board.github);
  board.github.answer = async (request: any) => (request.url.includes("/user/installations") ? { body: "{}", status: 503 } : answer(request));
  try {
    const { back, read } = await opened(ada);
    expect(back.status).toBe(303);
    expect(await read("/")).toContain("None yet");
    expect(await read("/acme/rocket")).toContain('"repository":"acme/rocket"');
  } finally {
    board.github.answer = answer;
  }
});

it("keeps nothing for a stranger's made-up session", async () => {
  await fetch(`${board.url}/`, { headers: { Cookie: `__Host-gboards=777777.${"a".repeat(72)}` } });
  expect(await board.sqlOf("Account", 777777, "SELECT name FROM sqlite_master WHERE name IN ('account', 'sessions', 'repositories')")).toEqual([]);
});

it("keeps of a person only their name and the projects they can push to", async () => {
  await opened(ada);
  expect(await board.sqlOf("Account", ada.id, "SELECT login FROM account")).toEqual([{ login: ada.login }]);
  expect((await board.sqlOf("Account", ada.id, "SELECT name FROM repositories ORDER BY name")).map(({ name }) => name)).toEqual(["acme/comet", "acme/rocket"]);
});

it("answers a stranger's invitation as if the project weren't here", async () => {
  const { browser } = await opened(ada);
  for (const fields of [{ add: "someone" }, { remove: "1" }]) {
    const real = await browser.post("/bob/diary/guests", fields as any);
    const made = await browser.post("/bob/nothing/guests", fields as any);
    expect([real.status, made.status]).toEqual([404, 404]);
    expect(await real.text()).toBe((await made.text()).replaceAll("nothing", "diary"));
  }
});

it("counts a stranger's lookups alike, whether a project is here or not", async () => {
  const lookups = async (account: Account) => (await board.sqlOf("Account", account.id, "SELECT count FROM limits WHERE kind = 'lookups'"))[0].count;
  const { read } = await opened(ada);
  for (const path of ["/bob/diary", "/bob/nothing"]) await read(path);
  expect(await lookups(ada)).toBe(2);
});
