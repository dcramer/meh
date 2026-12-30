import { extension, ui, type AccountPage } from "meh";

export default extension<AccountPage>({
  page: {
    async render({ account, get, cache }) {
      if (!account.signed_in) {
        return ui.nothing("Not signed in", "Sign in under Settings > Extensions.");
      }
      let rows = await cache.get<{ id: number; title: string }[]>("items");
      if (!rows) {
        rows = await get<{ id: number; title: string }[]>("https://acme.dev/items");
        await cache.set("items", rows, { ttl_ms: 60_000 });
      }
      return ui.rows(rows.map((row) => ({ title: row.title })));
    },
  },
});
