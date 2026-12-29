const LINK = "https://example.com/";
const PAUSE_MS = 2000;
const show = (id, text) => (document.getElementById(id).textContent = text);
const click = (id, listener) => document.getElementById(id).addEventListener("click", listener);
const open = (id, target) => meh.open(target).then(() => show(id, `The ${id} opened`), (error) => show(id, `The ${id}: ${error.message}`));

let [thread, other] = [];
let hasTried = false;
meh.on_render(({ threads }) => {
  [thread, other] = threads.items.map((it) => it.thread);
  show("other", `meh://thread/${other}`);
  if (hasTried) return;
  hasTried = true;
  void open("thread", { thread });
  void open("link", { link: LINK });
});

click("open-thread", () => void open("thread", { thread }));
click("open-other", () => void open("thread", { thread: other }));
click("open-link", () => void open("link", { link: LINK }));
let actions = 0;
click("run-action", async () => {
  const number = ++actions;
  const result = await meh.run_action("measure", { confirm: "Run it?" }).then((it) => it.status, (error) => error.message);
  show("action", `Action ${number}: ${result}`);
});

let pauses = 0;
let last = performance.now();
const tick = (now) => {
  if (now - last > PAUSE_MS) show("paused", `Paused ${++pauses}`);
  last = now;
  requestAnimationFrame(tick);
};
requestAnimationFrame(tick);
