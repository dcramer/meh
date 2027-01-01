import { randomUUID } from "node:crypto";
import { type Database, lockFor } from "./database.ts";
import type { Report, SendReport } from "./sentry_feedback.ts";

const DAY_MS = 24 * 60 * 60_000;
export const MOST_REPORTS_A_DAY = 5;

export class Reports {
  readonly #database: Database;
  readonly #send: SendReport;
  readonly #now: () => number;

  constructor(database: Database, send: SendReport, now: () => number) {
    this.#database = database;
    this.#send = send;
    this.#now = now;
  }

  async send(token: string, report: Report): Promise<"sent" | "reported_enough"> {
    const id = randomUUID();
    const isReserved = await this.#database.transaction(async (query) => {
      await lockFor(query, `report ${token}`);
      const recent = await query("SELECT 1 FROM reports WHERE token = $1 AND created_at > $2", [token, new Date(this.#now() - DAY_MS)]);
      if (recent.length >= MOST_REPORTS_A_DAY) return false;
      await query("INSERT INTO reports (id, token, created_at) VALUES ($1, $2, $3)", [id, token, new Date(this.#now())]);
      return true;
    });
    if (!isReserved) return "reported_enough";
    try {
      await this.#send(report);
    } catch (error) {
      await this.#database.query("DELETE FROM reports WHERE id = $1", [id]);
      throw error;
    }
    return "sent";
  }

  async cleanUp(): Promise<void> {
    await this.#database.query("DELETE FROM reports WHERE created_at < $1", [new Date(this.#now() - DAY_MS)]);
  }
}
