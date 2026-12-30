import { expect, it, onTestFinished } from "vitest";
import { Browser, signedIn, startBoard } from "./harness.ts";

async function start(settings: Record<string, string>) {
  const board = await startBoard(undefined, settings);
  onTestFinished(() => board.stop());
  return board;
}

it("keeps out the accounts and repositories that whoever runs it blocked", async () => {
  const board = await start({ BLOCKED_ACCOUNTS: "9, 66", BLOCKED_REPOSITORIES: "43" });
  const ada = board.github.account(1, "ada", true);
  const mallory = board.github.account(66, "mallory", true);
  board.github.add(43, "acme/spam");
  const { call } = await signedIn(board, ada);
  expect((await call("look")).isError).toBe(false);
  expect((await call("look", { repository: "acme/spam" })).text).toContain("isn't on dibs");
  const browser = new Browser(board, mallory);
  const back = await browser.request(browser.approveAtGitHub(await browser.request(`${board.url}/sign-in`)));
  expect(back.status).toBe(403);
  expect(await back.text()).toContain("blocked it");
  expect((await browser.request(`${board.url}/acme/rocket`)).headers.get("Set-Cookie")).toBeNull();
});

it("can be closed, and says where to report a problem", async () => {
  const closed = await start({ CLOSED: "1" });
  expect((await fetch(`${closed.url}/`)).status).toBe(503);
  const open = await start({ CONTACT_URL: "https://example.com/report" });
  expect(await (await fetch(`${open.url}/`)).text()).toContain('href="https://example.com/report"');
});
