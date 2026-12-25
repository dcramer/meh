import { assert, render, test, type Samples } from "meh/test";

const diff = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -8,3 +8,4 @@ fn
 const a = 1;
-// TODO: old
+console.log(a);
+const b = 2;
 const c = 3; // TODO: was here
@@ -40,0 +42,1 @@
+  // FIXME: later
`;
const thread = {
  changes: [
    { path: "a.ts", added: 3, removed: 1 },
    { path: "gone.ts", added: 0, removed: 9 },
  ],
  diffs: { "a.ts": diff },
};

export const samples: Samples = { panel: { thread } };

test("it finds what was added, and on which line", async () => {
  const glance = await render.glance({ thread });
  assert.deepEqual([glance?.badge, glance?.more], [2, "2 to look at"]);
  const { effects } = await (await render.panel({ thread })).click("Clean them up");
  const [said] = effects.sent;
  assert.match(said!, /- a\.ts:9 \(Debugging\): console\.log\(a\);/);
  assert.match(said!, /- a\.ts:42 \(To do\): \/\/ FIXME: later/);
  assert.ok(!said!.includes("old") && !said!.includes("was here"));
});
