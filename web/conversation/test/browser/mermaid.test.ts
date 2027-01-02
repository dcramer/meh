import assert from "node:assert/strict";
import { test } from "node:test";
import { looks } from "../../dev/looks.ts";
import type { Block, EventKind } from "../../src/proto.ts";
import { calls, frame, hostForTests, said, teller } from "./host.ts";

const host = hostForTests();

const FLOWCHART = "graph TD\n  A[Start] -->|Yes| B{Check}\n  B --> C[Done]";
const SEQUENCE = "sequenceDiagram\n  Alice->>Bob: Request\n  Bob-->>Alice: Response";
const STATE = "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running";
const BROKEN = "graph TD\n  A -->";

test("renders multiple mermaid diagrams with one shared lazy sandboxed iframe, toggles Diagram/Code, copies source, and preserves zoom on live theme switch", async () => {
  const { tab, scene } = await host.open("finished", {
    runsPages: false,
    edit: (s) => {
      s.events = [];
      s.summary.seq = 0;
    },
  });
  assert.equal(await tab.run("return document.querySelectorAll('iframe.mermaid-worker').length"), 0);
  assert.deepEqual(await said(tab, "frame"), []);

  const tell = teller(tab, scene);
  await tell({
    kind: "user_message",
    id: "m-user",
    device: "desk",
    content: [{ type: "text", text: `User flow:\n\n\`\`\`mermaid\n${STATE}\n\`\`\`` }],
  });
  await tell({
    kind: "agent_message",
    id: "m-agent",
    content: [{
      type: "text",
      text: [
        "Here are two diagrams:",
        "",
        `\`\`\`mermaid title="Auth flow"\n${FLOWCHART}\n\`\`\``,
        "",
        `\`\`\`mermaid\n${SEQUENCE}\n\`\`\``,
        "",
        "```mermaid\n   \n```",
      ].join("\n"),
    }],
  });

  await tab.until("return [...document.querySelectorAll('.is-mermaid .mermaid-img')].filter((img) => img.src.startsWith('data:image/svg+xml') && img.naturalWidth > 0).length === 3");
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid').length"), 3, "empty mermaid block stays plain code");
  assert.equal(await tab.run("return document.querySelectorAll('iframe.mermaid-worker').length"), 1);
  assert.equal(await tab.run("return document.querySelector('iframe.mermaid-worker').getAttribute('sandbox')"), "allow-scripts");
  const frameCalls = await said(tab, "frame");
  assert.equal(frameCalls.length, 1);
  assert.deepEqual(frameCalls[0]!.of, { is: "mermaid" });

  const svgs = await tab.run<string[]>("return [...document.querySelectorAll('.is-mermaid .mermaid-img')].map((img) => decodeURIComponent(img.src.slice('data:image/svg+xml;charset=utf-8,'.length)))");
  assert.equal(svgs.length, 3);
  for (const svg of svgs) {
    assert.match(svg, /^<svg\b/);
    assert.ok(!svg.includes("<foreignObject"), "pure SVG text labels only");
  }

  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid .code-file')[0].textContent"), "Auth flow");

  await tab.run("document.querySelectorAll('.is-mermaid')[1].querySelector('[title^=Show]').click()");
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid')[1].querySelector('.mermaid-stage').hidden"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid')[1].querySelector('.code-scroll').hidden"), false);

  await tab.run("document.querySelectorAll('.is-mermaid')[1].querySelector('[title^=Show]').click()");
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid')[1].querySelector('.mermaid-stage').hidden"), false);
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid')[1].querySelector('.code-scroll').hidden"), true);

  await tab.run("document.querySelectorAll('.is-mermaid')[1].querySelector('.copy').click()");
  const copied = (await calls(tab)).filter((call) => call.call === "copy");
  assert.equal(copied.at(-1)?.text, FLOWCHART);

  await tab.run("document.querySelectorAll('.is-mermaid')[1].querySelector('.mermaid-canvas').click()");
  await tab.until("return document.querySelector('dialog.viewer')?.open === true");
  assert.equal(await tab.run("return document.querySelector('dialog.viewer').getAttribute('aria-label')"), "Auth flow");
  assert.equal(await tab.run("return document.querySelector('dialog.viewer .viewer-name').textContent"), "Auth flow");
  assert.equal(await tab.run("return document.querySelector('dialog.viewer .viewer-acts .copy').title"), "Copy source");
  assert.equal(await tab.run("return [...document.querySelectorAll('dialog.viewer .viewer-acts button:not([hidden])')].length"), 1);

  await tab.run("document.querySelector('dialog.viewer .viewer-acts .copy').click()");
  const copiedFromViewer = (await calls(tab)).filter((call) => call.call === "copy");
  assert.equal(copiedFromViewer.length, 2);
  assert.equal(copiedFromViewer.at(-1)?.text, FLOWCHART);

  await tab.run("document.querySelector('dialog.viewer .viewer-zoom button:last-child').click()");
  assert.equal(await tab.run("return document.querySelector('dialog.viewer .viewer-stage').classList.contains('zoomed')"), true);

  const darkSrc = await tab.run<string>("return document.querySelectorAll('.is-mermaid .mermaid-img')[1].src");
  await tab.run(`meh.hear({ tell: "look", look: ${JSON.stringify(looks.meh_light)} });`);
  await tab.until(`return document.querySelectorAll('.is-mermaid .mermaid-img')[1].src !== ${JSON.stringify(darkSrc)}`);
  const lightSrc = await tab.run<string>("return document.querySelectorAll('.is-mermaid .mermaid-img')[1].src");
  assert.ok(decodeURIComponent(lightSrc).includes(looks.meh_light.colours.text!));
  assert.ok(decodeURIComponent(darkSrc).includes(looks.meh_dark.colours.text!));
  assert.equal(await tab.run("return document.querySelector('dialog.viewer .viewer-stage').classList.contains('zoomed')"), true, "live theme switch preserves zoom");

  await tab.run("document.querySelector('dialog.viewer').close()");
  assert.deepEqual(tab.errors, []);
});

test("invalid syntax falls back cleanly to code view with sentence-case error badge and no error bomb SVG", async () => {
  const { tab, scene } = await host.open("finished", {
    edit: (s) => {
      s.events = [];
      s.summary.seq = 0;
    },
  });
  const tell = teller(tab, scene);
  await tell({
    kind: "agent_message",
    id: "m-bad",
    content: [{ type: "text", text: `\`\`\`mermaid\n${BROKEN}\n\`\`\`` }],
  });

  await tab.until("return !document.querySelector('.is-mermaid .mermaid-err').hidden");
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .mermaid-err').textContent"), "Syntax error");
  assert.ok((await tab.run<string>("return document.querySelector('.is-mermaid .mermaid-err').title")).length > 0);
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .mermaid-stage').hidden"), true);
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .code-scroll').hidden"), false);
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .code-acts button').hidden"), true);
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .mermaid-img').getAttribute('src')"), null);
  assert.deepEqual(tab.errors, []);
});

test("hostile mermaid syntax and oversized input cannot execute script, leak to the network, or wedge the worker", async () => {
  const { tab, scene, server } = await host.open("finished", {
    edit: (s) => {
      s.events = [];
      s.summary.seq = 0;
    },
  });
  const hostile = [
    '%%{init: {"securityLevel": "loose"}}%%',
    "graph TD",
    '  A["<script>top.pwned()</script><img src=x onerror=top.pwned()>"] --> B["<image href=https://evil.example/leak.png>"]',
    '  click A "javascript:top.pwned()" "Click me"',
  ].join("\n");
  const oversized = `graph TD\n${"  A --> B\n".repeat(6000)}`;
  const tell = teller(tab, scene);
  await tell({
    kind: "agent_message",
    id: "m-hostile",
    content: [{
      type: "text",
      text: `\`\`\`mermaid\n${oversized}\n\`\`\`\n\n\`\`\`mermaid\n${hostile}\n\`\`\``,
    }],
  });

  await tab.until("return !document.querySelectorAll('.is-mermaid .mermaid-err')[0].hidden");
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid .mermaid-err')[0].textContent"), "Too large to draw");

  await tab.until("return document.querySelectorAll('.is-mermaid .mermaid-img')[1]?.naturalWidth > 0 || !document.querySelectorAll('.is-mermaid .mermaid-err')[1].hidden");
  const src = await tab.run<string | null>("return document.querySelectorAll('.is-mermaid .mermaid-img')[1]?.getAttribute('src')");
  if (src) {
    const svg = decodeURIComponent(src.slice("data:image/svg+xml;charset=utf-8,".length));
    assert.ok(!/<script\b/i.test(svg));
    assert.ok(!/javascript:/i.test(svg));
    assert.ok(!/<foreignObject\b/i.test(svg));
  }
  assert.equal(await tab.run("return window.wasPwned ?? false"), false);
  assert.deepEqual(server.leaks, []);
  assert.deepEqual(tab.errors, []);
});

test("a diagram that's still being written waits until its fence closes", async () => {
  const { tab } = await host.open("running");
  const live = (append: string) => tab.run(`meh.hear({ tell: "live", live: ${JSON.stringify({ live: "text", message: "m-stream", append })} }); ${frame}`);
  await tab.run("document.querySelector('.turn:last-child .fold .act').click()");
  await live("Intro.\n\n```mermaid\ngraph TD\n  A -->");
  await tab.until("return document.body.textContent.includes('Intro.')");
  assert.equal(await tab.run("return document.querySelectorAll('.is-mermaid, iframe.mermaid-worker').length"), 0);
  await live("|Yes| B\n```\n\nAfter.");
  await tab.until("return document.querySelector('.is-mermaid .mermaid-img')?.naturalWidth > 0");
  assert.deepEqual(tab.errors, []);
});

test("leaving a thread while it draws doesn't stop the next thread's diagrams", async () => {
  const { tab, scene } = await host.open("finished", { edit: (s) => { s.events = []; s.summary.seq = 0; } });
  await tab.run("window.holds = true; addEventListener('message', (event) => { if (window.holds && event.data?.type === 'mermaid-result') { event.stopImmediatePropagation(); window.held = true; } }, true);");
  const diagram = (id: string, source: string): EventKind => ({ kind: "agent_message", id, content: [{ type: "text", text: `\`\`\`mermaid\n${source}\n\`\`\`` }] });
  await teller(tab, scene)(diagram("m-first", FLOWCHART));
  await tab.until("return window.held === true");
  const summary = { ...scene.summary, seq: 0 };
  await tab.run(`window.holds = false; meh.hear({ tell: "load", thread: "other-thread", summary: ${JSON.stringify(summary)}, events: [], place: null, sending: [], picturesHere: [] }); ${frame}`);
  await teller(tab, { events: [], summary })(diagram("m-second", SEQUENCE));
  await tab.until("return document.querySelector('.is-mermaid .mermaid-img')?.naturalWidth > 0");
  assert.deepEqual(tab.errors, []);
});

test("words found in a diagram show its code, which can wrap like other code", async () => {
  const { tab, scene } = await host.open("finished", { edit: (s) => { s.events = []; s.summary.seq = 0; } });
  const long = `${FLOWCHART}\n${Array.from({ length: 40 }, (_, i) => `  C --> N${i}`).join("\n")}\n  N1 --> Limiter`;
  await teller(tab, scene)({ kind: "agent_message", id: "m-found", content: [{ type: "text", text: `\`\`\`mermaid\n${long}\n\`\`\`` }] });
  await tab.until("return document.querySelector('.is-mermaid .mermaid-img')?.naturalWidth > 0");
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .code-wrap').checkVisibility()"), false);
  const height = await tab.run<number>(`meh.hear({ tell: "find", seq: 1, words: ["limiter"] }); ${frame} return [...CSS.highlights.get("found")][0].getBoundingClientRect().height`);
  assert.ok(height > 0);
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .code-scroll').classList.contains('is-folded')"), false);
  await tab.run("document.querySelector('.is-mermaid .code-wrap').click()");
  assert.equal(await tab.run("return document.querySelector('.is-mermaid pre').classList.contains('is-wrapped')"), true);
  assert.deepEqual(tab.errors, []);
});

test("switching threads tears down the worker and transient failures are not cached", async () => {
  const { tab, scene } = await host.open("finished", {
    edit: (s) => {
      s.events = [];
      s.summary.seq = 0;
    },
  });
  await tab.run(`window.blockMermaidOnce = true; const prevHeard = window.heard; window.heard = (said) => { if (said.call === "frame" && said.of?.is === "mermaid" && window.blockMermaidOnce) { window.blockMermaidOnce = false; posted.push(said); queueMicrotask(() => meh.hear({ tell: "frame", id: said.id, address: null })); return; } prevHeard(said); };`);

  const tell = teller(tab, scene);
  await tell({
    kind: "agent_message",
    id: "m-fail",
    content: [{ type: "text", text: `\`\`\`mermaid\n${FLOWCHART}\n\`\`\`` }],
  });
  await tab.until("return !document.querySelector('.is-mermaid .mermaid-err').hidden");
  assert.equal(await tab.run("return document.querySelector('.is-mermaid .mermaid-err').textContent"), "Couldn't draw diagram");

  await tab.run(`meh.hear({ tell: "look", look: ${JSON.stringify(looks.meh_dark)} });`);
  await tab.until("return document.querySelector('.is-mermaid .mermaid-img')?.naturalWidth > 0");
  assert.equal(await tab.run("return document.querySelectorAll('iframe.mermaid-worker').length"), 1);

  await tab.run(`meh.hear({ tell: "load", thread: "other-thread", summary: ${JSON.stringify({ ...scene.summary, seq: 0 })}, events: [], place: null, sending: [], picturesHere: [] }); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('iframe.mermaid-worker').length"), 0);
  assert.deepEqual(tab.errors, []);
});

test("opened .md and standalone .mmd files render in BlockViewer and close an open Viewer on live refresh", async () => {
  const { tab, scene } = await host.open("finished", { isOneBlock: true });
  const mdBlock: Block = {
    type: "resource",
    uri: "meh://shown/architecture.md",
    mime: "text/markdown",
    data: { text: `# Architecture\n\n\`\`\`mermaid\n${FLOWCHART}\n\`\`\`\n` },
  };
  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, hasExpired: false, at: { seq: 1, index: 0 }, block: ${JSON.stringify(mdBlock)}, path: "architecture.md" });`);
  await tab.until("return document.querySelector('.prose .is-mermaid .mermaid-img')?.naturalWidth > 0");

  const mmdBlock: Block = {
    type: "resource",
    uri: "meh://shown/flow.mmd",
    mime: "text/vnd.mermaid",
    data: { text: SEQUENCE },
  };
  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, hasExpired: false, at: { seq: 2, index: 0 }, block: ${JSON.stringify(mmdBlock)}, path: "flow.mmd" });`);
  await tab.until("return document.querySelector('.mermaid-file .is-mermaid .mermaid-img')?.naturalWidth > 0");
  assert.equal(await tab.run("return document.querySelector('.mermaid-file .code-file').textContent"), "flow.mmd");
  await tab.run("document.querySelector('.mermaid-file .mermaid-canvas').click()");
  await tab.until("return document.querySelector('dialog.viewer')?.open === true");

  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, hasExpired: false, at: { seq: 2, index: 0 }, block: ${JSON.stringify(mmdBlock)}, path: "flow.mmd" }); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('dialog.viewer')?.open ?? false"), false);
  await tab.until("return document.querySelector('.mermaid-file .is-mermaid .mermaid-img')?.naturalWidth > 0");
  await tab.run("document.querySelector('.mermaid-file .mermaid-canvas').click()");
  await tab.until("return document.querySelector('dialog.viewer')?.open === true");
  assert.deepEqual(tab.errors, []);
});

test("diagrams are engraved: one ink, a hatched shadow, and only the colours their author chose", async () => {
  const { tab } = await host.open("mermaidKinds", { runsPages: false, theme: "meh_dark" });
  await tab.until("return document.querySelectorAll('.is-mermaid').length > 0 && [...document.querySelectorAll('.is-mermaid .mermaid-img')].every((img) => img.naturalWidth > 0)");
  const { text, ink: page, quiet, raise } = looks.meh_dark.colours;
  const drawn = await tab.run<string[]>("return [...document.querySelectorAll('.is-mermaid .mermaid-img')].map((img) => decodeURIComponent(img.src.slice(img.src.indexOf(',') + 1)))");
  assert.equal(drawn.length, 12);
  for (const svg of drawn) {
    assert.match(svg, /<style>@font-face\{font-family:"Shantell Sans"/);
    assert.doesNotMatch(svg, /"#(?:fff4dd|efefef|dedede|08427b|1168bd)"/i, "nothing keeps a colour that Mermaid chose");
    const kept = new RegExp(`<(?:rect|circle|path|polygon) [^>]*fill="${raise}"[^>]*>`).exec(svg)?.[0];
    if (!svg.includes("mermaid-gantt")) assert.equal(kept, undefined, "no box keeps Mermaid's own fill");
  }
  const flow = drawn[0]!;
  const nodeOf = (id: string) => flow.slice(flow.indexOf(`data-id="${id}" data-ast="n:`)).split("</text>")[0]!;
  const inkOfHatch = (node: string) => new RegExp(`id="${/url\(#([^)]+)\)/.exec(node)![1]}"[^>]*><path [^>]*stroke="([^"]+)"`).exec(flow)![1];
  for (const [id, ink, shadow] of [["W", text, quiet], ["G", "#f96", "#f96"], ["X", "#1f6feb", "#1f6feb"]] as const) {
    const node = nodeOf(id);
    assert.ok(node.includes(`stroke="${ink}"`) && node.includes(`fill="${page}"`), `${id}: ${node}`);
    assert.equal(inkOfHatch(node), shadow, id);
  }
  assert.match(flow, /class="edge [^>]*><path [^>]*stroke="#e5534b"/);
  assert.match(flow, /class="edgeLabel"[^>]*><rect [^>]*stroke="none"/);
});
