import { randomBytes } from "node:crypto";
import { PGlite } from "@electric-sql/pglite";
import { type Listen, type NotificationHandlers, postgresNotifications } from "../src/buses/notifications.ts";
import { type Database, postgres } from "../src/database.ts";

const REAL = process.env.TEST_DATABASE_URL;
let shared: Promise<PGlite> | undefined;

export class TestPostgres {
  readonly database: Database;
  readonly close: () => Promise<void>;
  readonly statements: { text: string; values: unknown[] }[] = [];
  readonly #listen: Listen;
  readonly #connected = new Set<NotificationHandlers>();
  isAway = false;
  isSilent = false;
  losesAnswerTo: ((values: unknown[]) => boolean) | undefined;

  private constructor(database: Database, listen: Listen, close: () => Promise<void>) {
    const refuseWhileAway = (): void => {
      if (this.isAway) throw Object.assign(new Error("The test took the database away"), { code: "ECONNREFUSED" });
    };
    this.database = {
      query: async (text, values = []) => {
        refuseWhileAway();
        const rows = await database.query<never>(text, values);
        this.statements.push({ text, values });
        if (this.losesAnswerTo?.(values)) {
          this.losesAnswerTo = undefined;
          throw new Error("Query read timeout");
        }
        return rows;
      },
      transaction: async (run) => {
        refuseWhileAway();
        return database.transaction(run);
      },
    };
    this.#listen = listen;
    this.close = close;
  }

  static async start(): Promise<TestPostgres> {
    if (!REAL) {
      shared ??= PGlite.create();
      const lite = await shared;
      const database: Database = {
        query: async <Row>(text: string, values?: unknown[]) => (await lite.query<Row>(text, values)).rows,
        transaction: (run) => lite.transaction((tx) => run(async <Row>(text: string, values?: unknown[]) => (await tx.query<Row>(text, values)).rows)),
      };
      const listen: Listen = async (channel, { onNotification }) => {
        const unlisten = await lite.listen(channel, onNotification);
        return { check: async () => void (await lite.query("SELECT 1")), close: () => void unlisten() };
      };
      return new TestPostgres(database, listen, async () => void (await lite.exec("DROP SCHEMA public CASCADE; CREATE SCHEMA public")));
    }
    const schema = `test_${randomBytes(8).toString("hex")}`;
    const url = new URL(REAL);
    url.searchParams.set("options", `-c search_path=${schema}`);
    const database = postgres(url.toString());
    await database.query(`CREATE SCHEMA ${schema}`);
    return new TestPostgres(database, postgresNotifications(REAL), async () => {
      await database.query(`DROP SCHEMA ${schema} CASCADE`);
      await database.close();
    });
  }

  readonly listen: Listen = async (channel, handlers) => {
    if (this.isAway) throw Object.assign(new Error("The test took the database away"), { code: "ECONNREFUSED" });
    const client = await this.#listen(channel, { ...handlers, onNotification: () => this.isSilent || handlers.onNotification() });
    this.#connected.add(handlers);
    return {
      check: async () => {
        if (this.isSilent || this.isAway) throw new Error("Query read timeout");
        await client.check();
      },
      close: () => {
        this.#connected.delete(handlers);
        client.close();
      },
    };
  };

  get listening(): number {
    return this.#connected.size;
  }

  dropNotifications(): void {
    for (const handlers of [...this.#connected]) handlers.onLost(new Error("Connection terminated unexpectedly"));
  }
}
