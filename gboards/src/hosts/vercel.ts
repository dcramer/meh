import pg from "pg";
import { readSettings } from "./node/settings.ts";
import { createPostgresListener } from "./postgres/listener.ts";
import type { Query } from "./postgres/query.ts";

const settings = readSettings(process.env);
const connectionString = process.env.DATABASE_URL;
if (!connectionString) throw new Error("Set DATABASE_URL to a Postgres database. README.md says how.");

const pool = new pg.Pool({ connectionString, max: 5, idleTimeoutMillis: 5_000, connectionTimeoutMillis: 10_000 });
pool.on("error", (error) => console.error("database_connection_lost", error.message));
const query: Query = async (text, values) => (await pool.query(text, values)).rows;

export default createPostgresListener(settings, query, { cleanupSecret: process.env.CRON_SECRET });
