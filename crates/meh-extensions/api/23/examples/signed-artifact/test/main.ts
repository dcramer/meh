import { assert, render, test } from "meh/test";

test("offers to sign in", async () => {
  const view = await render.artifact({ artifact: { account: { signed_in: false } } });
  assert.match(view.text, /Sign in to upload/);
  assert.ok(!view.text.includes("[Upload]"));
});

test("uploads once signed in", async () => {
  const view = await render.artifact({
    artifact: {
      account: { signed_in: true },
      responses: { "POST https://files.acme.dev/api/files": { status: 201, json: { url: "https://files.acme.dev/1" } } },
    },
  });
  const after = await view.click("Upload");
  assert.equal(after.effects.http?.length, 1);
});
