/// <reference lib="dom" />
import type { Meh } from "meh";
import type { Data } from "./main";

declare const meh: Meh<Data>;

const DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const [header, grid, says] = [document.querySelector("header")!, document.querySelector("#hours")!, document.querySelector("#says")!];

const button = (text: string, label: string, does: () => void) => {
  const it = Object.assign(document.createElement("button"), { textContent: text, ariaLabel: label });
  it.addEventListener("click", does);
  return it;
};
const goes = (to: Parameters<typeof meh.open>[0]) => () => void meh.open(to).catch((why: Error) => (says.textContent = why.message));

meh.draws(({ data }) => {
  const lengths = [1, 4].map((weeks) => {
    const it = button(weeks === 1 ? "A week" : `${weeks} weeks`, "", goes({ at: { weeks }, replace: true }));
    it.ariaPressed = `${weeks === data.weeks}`;
    return it;
  });
  header.replaceChildren(...lengths, Object.assign(button("Open the orders", "", goes({ link: data.link })), { id: "open" }));

  const most = Math.max(1, ...data.hours.map((it) => it.orders));
  const days = DAYS.flatMap((name, day) => {
    const hours = Array.from({ length: 24 }, (_, hour) => {
      const orders = data.hours.find((it) => it.day === day && it.hour === hour)?.orders ?? 0;
      const said = `${name}, ${hour}:00: ${orders === 1 ? "1 order" : `${orders} orders`}`;
      const it = button("", said, () => (says.textContent = said));
      it.style.setProperty("--busy", `${orders / most}`);
      return it;
    });
    return [Object.assign(document.createElement("span"), { textContent: name.slice(0, 3) }), ...hours];
  });
  grid.replaceChildren(...days);
});
