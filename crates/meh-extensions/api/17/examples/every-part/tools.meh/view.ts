import type { Meh } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

meh.on_render(({ data, threads }) => {
  document.querySelector("h1")!.textContent = data.title;
  document.querySelector("ul")!.replaceChildren(...(threads?.items ?? []).map(({ title }) => Object.assign(document.createElement("li"), { textContent: title })));
});
