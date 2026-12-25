const say = (note) => parent.postMessage({ note }, "*");
const box = (id, made = document.createElement("button")) => {
  made.id = id;
  made.textContent = id;
  return document.body.appendChild(made);
};
const forged = document.createElement("label");
forged.append(document.createElement("button"));
forged.hidden = true;
document.body.append(forged);
const opens = (at) => meh.open({ at }).then(() => say(`${at}: done`), (error) => say(`${at}: ${error.message}`));

box("once").onclick = () => opens("once");
const twice = box("twice");
for (const name of ["pointerdown", "mousedown", "pointerup", "mouseup"]) twice.addEventListener(name, () => opens(`twice at ${name}`));
twice.onclick = async () => {
  opens("twice, the first");
  opens("twice, the second");
  forged.click();
  await meh.act("twice").catch(() => {});
  for (const ms of [0, 50, 700]) {
    await new Promise((done) => setTimeout(done, ms));
    forged.click();
    await meh.act("twice, later").catch(() => {});
  }
  say("twice is over");
};
const pad = box("pad", document.createElement("div"));
for (const name of ["pointerdown", "pointermove", "pointerup", "click"]) {
  pad.addEventListener(name, () => {
    forged.click();
    opens(`pad at ${name}`);
    if (name === "click") setTimeout(() => say("pad is over"), 50);
  });
}
const act = box("act");
act.onclick = () => meh.act("asks", { about: { a: 1 }, confirm: "Ask it?" }).then((did) => say(`act: ${JSON.stringify(did)}`), (error) => say(`act: ${error.message}`));
const field = box("field", document.createElement("input"));
field.oninput = () => opens(`typed ${field.value}`);
box("big").onclick = () => meh.open({ at: "a".repeat(70_000) }).catch((error) => say(`big: ${error.message}`));
meh.draws(({ at, data, theme }) => say(`drawn ${JSON.stringify({ at, data, theme, kept: meh.kept })}`));
document.addEventListener("keydown", (event) => event.key === "j" && event.preventDefault());
