import type { Meh } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const [header, grid, status] = [document.querySelector("header")!, document.querySelector("#hours")!, document.querySelector("#status")!];

const button = (text: string, label: string, onClick: () => void) => {
  const it = Object.assign(document.createElement("button"), { textContent: text, ariaLabel: label });
  it.addEventListener("click", onClick);
  return it;
};
const opens = (target: Parameters<typeof meh.open>[0]) => () => void meh.open(target).catch((error: Error) => (status.textContent = error.message));

meh.on_render(({ data }) => {
  const periods = [1, 4].map((weeks) => {
    const it = button(weeks === 1 ? "A week" : `${weeks} weeks`, "", opens({ at: { weeks }, replace: true }));
    it.ariaPressed = `${weeks === data.weeks}`;
    return it;
  });
  header.replaceChildren(...periods, Object.assign(button("Open the orders", "", opens({ link: data.link })), { id: "open" }));

  const most = Math.max(1, ...data.hours.map((it) => it.orders));
  const days = DAYS.flatMap((name, day) => {
    const hours = Array.from({ length: 24 }, (_, hour) => {
      const orders = data.hours.find((it) => it.day === day && it.hour === hour)?.orders ?? 0;
      const label = `${name}, ${hour}:00: ${orders === 1 ? "1 order" : `${orders} orders`}`;
      const it = button("", label, () => (status.textContent = label));
      it.style.setProperty("--busy", `${orders / most}`);
      return it;
    });
    return [Object.assign(document.createElement("span"), { textContent: name.slice(0, 3) }), ...hours];
  });
  grid.replaceChildren(...days);
});
