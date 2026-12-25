import { assert, test, tries, type Answer, type PretendAccount, type Samples } from "meh/test";

const API = "https://acme.dev/api";
const web: Answer = { json: [{ id: "1", name: "shop" }] };
const account: PretendAccount = {
  signed_in: true,
  user_id: "7",
  sends_to: { label: "shop", value: "1" },
  answers: {
    [`${API}/errors?user=7&days=7`]: { json: [{ day: "Monday", count: 3 }] },
    [`${API}/errors?user=7&days=30`]: { status: 503 },
    [`${API}/teams`]: { json: [{ id: "web", name: "Web" }, { id: "ops", name: "Ops" }] },
    [`${API}/teams/web/projects`]: web,
    [`${API}/teams/ops/projects`]: { json: [] },
    [`${API}/projects/1/keys`]: { json: [{ dsn: { public: "https://key@acme.dev/1" } }] },
  },
};

export const samples: Samples = { page: { account }, settings: { account } };

test("a page asks for its days", async () => {
  const page = await tries.page({ account });
  assert.deepEqual(page.requests, [`${API}/errors?user=7&days=7`]);
  assert.deepEqual(page.data.children[1].rows[0].trend, [{ value: 3, says: "3 on Monday" }]);
  await assert.rejects(() => page.pick("Days", "30"), /503/);
  assert.match((await tries.page({ account: { signed_in: false } })).text, /Not signed in/);
});

test("settings pick a project, or make one", async () => {
  const settings = await tries.settings({ account });
  assert.deepEqual((await settings.pick("Send your threads to", "shop")).effects.sends_threads_to, [{ url: `${API}/projects/1/keys`, pointer: "/0/dsn/public", label: "shop", value: "1" }]);
  assert.deepEqual((await settings.pick("Send your threads to", "Off")).effects.sends_threads_to, [null]);
});

test("threads go only where the service has a key", async () => {
  const sendsWith = async (keys: Answer) => {
    const answers = { [`${API}/teams`]: { json: [{ id: "web", name: "Web" }] }, [`${API}/teams/web/projects`]: web, [`${API}/projects/1/keys`]: keys };
    return (await tries.settings({ account: { answers } })).pick("Send your threads to", "shop");
  };
  await assert.rejects(sendsWith({ status: 403 }), /acme\.dev answered 403/);
  await assert.rejects(sendsWith({ json: [] }), /acme\.dev has no public DSN for shop/);
  await assert.rejects(sendsWith({ json: [{ dsn: { public: "https://key@acme.org/1" } }] }), /acme\.org, which isn't one of the hosts/);
});

test("what a service says no to is said", async () => {
  const answers = (url: string): Answer | undefined => (url === `${API}/teams` ? { status: 403 } : undefined);
  assert.match((await tries.settings({ account: { answers } })).text, /answered 403/);
  const taken = (await tries.settings({ account })).click("New project", { typed: "shop" });
  await assert.rejects(taken, { message: /You have that one already/ });
});
