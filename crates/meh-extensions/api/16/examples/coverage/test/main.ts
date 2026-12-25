import { assert, test, tries, type PretendThread, type Samples } from "meh/test";

const LCOV = "TN:\nSF:/home/me/calc/src/a.ts\nLF:10\nLH:4\nend_of_record\nSF:src/b.ts\nLF:4\nLH:4\nend_of_record\n";
const SUMMARY = JSON.stringify({ total: { lines: { pct: 70 } }, "/home/me/calc/src/a.ts": { lines: { pct: 40 } }, "/home/me/calc/src/b.ts": { lines: { pct: 100 } } });
const REPORTS = ["lcov.info", "coverage/lcov.info", "coverage/coverage-summary.json"];

const changes = [{ path: "src/a.ts", added: 3, removed: 1 }];
const its = (reports: Record<string, string>): { thread: PretendThread } => ({ thread: { changes, files: { ...Object.fromEntries(REPORTS.map((path) => [path, null])), ...reports } } });

export const samples: Samples = { panel: its({ "lcov.info": LCOV }) };

test("it shows what changed from any report", async () => {
  const all = { "lcov.info": LCOV, "coverage/lcov.info": "SF:a.ts\nLH:4\nLF:10\nend_of_record\n", "coverage/coverage-summary.json": SUMMARY };
  for (const [path, report] of Object.entries(all)) {
    const given = its({ [path]: report });
    assert.equal((await tries.glance(given))?.more, "1 below 60%", path);
    const { children } = (await tries.panel(given)).data;
    assert.deepEqual(children[0], { view: "meter", label: "src/a.ts", percent: 40 });
    assert.equal(children.length, 2);
  }
});

test("what nobody measured is never called covered", async () => {
  assert.equal((await tries.glance(its({ "lcov.info": "SF:b.ts\nLF:1\nLH:1\nend_of_record\n" })))?.more, "Nothing measured");
  assert.equal((await tries.glance(its({})))?.more, "No report yet");
});
