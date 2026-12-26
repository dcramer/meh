import assert from "node:assert/strict";
import { test } from "node:test";
import { linesOf } from "../src/diff.ts";

const kinds = (text: string) => linesOf(text).map((line) => line.is || "same");

test("what's removed or added is marked, also when it starts like the name of a file", () => {
  assert.deepEqual(kinds("@@ -1,3 +1,2 @@\n select 1;\n--- the old way\n-select 2;\n+++i;"), ["at", "same", "del", "del", "add"]);
  assert.deepEqual(kinds("-a\n--- b\n+c"), ["del", "del", "add"]);
  assert.deepEqual(kinds("---\n+++"), ["del", "add"], "lines of --- and +++ alone, as in front matter");
});

test("the names of the files aren't marked as removed and added", () => {
  const names = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b";
  assert.deepEqual(kinds(names), ["at", "at", "at", "at", "at", "del", "add"]);
  assert.deepEqual(kinds("--- /dev/null\n+++ b/x\n+a\n--- a/y\n+++ /dev/null\n-b"), ["at", "at", "add", "at", "at", "del"]);
});

test("paired removed and added lines mark intraline changes", () => {
  const lines = linesOf("@@ -1 +1 @@\n-const value = oldName;\n+const value = newName;");
  assert.deepEqual(
    lines[1]!.changed?.map(([s, e]) => lines[1]!.text.slice(s, e)),
    ["oldName"],
  );
  assert.deepEqual(
    lines[2]!.changed?.map(([s, e]) => lines[2]!.text.slice(s, e)),
    ["newName"],
  );
});

test("intraline diff preserves UTF-16 surrogate pairs and Unicode words", () => {
  const emoji = linesOf('@@ -1 +1 @@\n-const icon = "🚀";\n+const icon = "🛸";');
  assert.deepEqual(
    emoji[1]!.changed?.map(([s, e]) => emoji[1]!.text.slice(s, e)),
    ["🚀"],
  );
  assert.deepEqual(
    emoji[2]!.changed?.map(([s, e]) => emoji[2]!.text.slice(s, e)),
    ["🛸"],
  );

  const unicode = linesOf("@@ -1 +1 @@\n-let place = café;\n+let place = bistro;");
  assert.deepEqual(
    unicode[1]!.changed?.map(([s, e]) => unicode[1]!.text.slice(s, e)),
    ["café"],
  );
  assert.deepEqual(
    unicode[2]!.changed?.map(([s, e]) => unicode[2]!.text.slice(s, e)),
    ["bistro"],
  );
});
