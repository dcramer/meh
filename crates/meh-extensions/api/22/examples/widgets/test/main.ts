import { assert, render, test } from "meh/test";

test("renders a tool widget", async () => {
  const widget = await render.widget({
    tool: "get_item",
    status: "done",
    content: [],
    structured: { id: "ITEM-1", name: "Widget", url: "https://acme.dev/items/1" },
  });
  assert.equal(widget?.title, "ITEM-1 · Widget");
  assert.equal(widget?.link?.url, "https://acme.dev/items/1");
  assert.deepEqual(widget?.blocks, [{ block: "facts", rows: [["ID", "ITEM-1"]] }]);
});
