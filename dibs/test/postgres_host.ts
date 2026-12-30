import { createServer } from "node:http";
import { readPublicFiles } from "../src/hosts/files.ts";
import { readSettings } from "../src/hosts/settings.ts";
import { createPostgresListener } from "../src/hosts/postgres/listener.ts";
import { createTables, type Query } from "../src/hosts/postgres/query.ts";
import { openEmptyPostgres } from "./empty_postgres.ts";

const database = await openEmptyPostgres();
const query: Query = async (text, values) => (await database.query(text, values)).rows as any[];
await createTables(query);

const settings = readSettings(process.env);
const options = { limits: JSON.parse(process.env.LIMITS!), files: readPublicFiles("public"), cleanupSecret: process.env.CRON_SECRET! };
const servers = [createPostgresListener(settings, query, options), createPostgresListener(settings, query, options)];
let turn = 0;
let isOnOneServer = false;
const server = createServer((incoming, outgoing) => void servers[turn++ % (isOnOneServer ? 1 : servers.length)]!(incoming, outgoing));
server.listen(settings.port, "127.0.0.1", () => process.send!("ready"));

process.on("message", async (asked: { isOnOneServer: boolean } | { id: number; text: string; values: unknown[] }) => {
  if ("isOnOneServer" in asked) isOnOneServer = asked.isOnOneServer;
  else process.send!({ id: asked.id, rows: await query(asked.text, asked.values) });
});
process.once("SIGTERM", () => process.exit(0));
