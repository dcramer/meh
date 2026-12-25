import { extension, ui, type Account, type Page } from "meh";

type At = { weeks: number };
type Hour = { day: number; hour: number; orders: number };
type Orders = { hours?: Hour[] };
export type Data = At & { hours: Hour[]; link: string };

const SHOP = "https://acme.dev";

const page: Page<At, Account> = {
  async render({ account, get }, { weeks } = { weeks: 1 }) {
    if (!account.signed_in) return ui.nothing("Not signed in", "Sign in under Settings > Extensions.");
    const { hours = [] } = await get<Orders>(`${SHOP}/api/orders?weeks=${weeks}`).catch((): Orders => ({}));
    if (!hours.length) return ui.nothing("Nothing to show", "Acme didn't say when people order.");
    const sum = hours.reduce((all, it) => all + it.orders, 0);
    return ui.html<Data>({ data: { weeks, hours, link: `${SHOP}/orders` }, text: `${sum} orders in ${weeks === 1 ? "a week" : `${weeks} weeks`}` });
  },
};

export default extension({ page });
