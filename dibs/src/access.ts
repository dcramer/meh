import { GitHubUnavailable, NotInstalled, type RepositoryApp, type User } from "./github.ts";
import { type Counts, isOverLimit } from "./limits.ts";
import type { Sql } from "./host.ts";

const RECHECK_MS = 5 * 60_000;
export const GUEST_MS = 30 * 24 * 60 * 60_000;
const UNUSED_MS = 40 * 24 * 60 * 60_000;
const TURNED_AWAY_MS = 60_000;
const MOST_TURNED_AWAY = 1_000;
const MOST_STRANGERS_A_MINUTE = 60;

export type Role = "push" | "guest";
type Outage = "github_unavailable" | "not_installed";
export type Refusal = "signed_out" | "no_access" | "not_accepted" | Outage;
export const STATUS_OF_REFUSAL: Record<Refusal | "too_often", number> = { signed_out: 401, no_access: 404, not_accepted: 404, not_installed: 404, too_often: 429, github_unavailable: 503 };
export type Access = { allowed: true; role: Role; login: string } | { allowed: false; reason: Refusal };

type KnownPerson = { id: number; login: string; can_push: number; checked_at: number };

export class AccessControl {
  private readonly answered = new Map<number, number>();
  private asked = 0;
  private readonly refreshing = new Map<number, Promise<Outage | undefined>>();
  private readonly turnedAway = new Map<number, number>();
  private readonly strangers: Counts = new Map();

  constructor(
    private readonly sql: Sql,
    private readonly app: RepositoryApp,
  ) {}

  createTables() {
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS people (
        id INTEGER PRIMARY KEY, login TEXT NOT NULL, can_push INTEGER NOT NULL, checked_at INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS guests (
        id INTEGER PRIMARY KEY, login TEXT NOT NULL, added_by INTEGER NOT NULL, added_by_login TEXT NOT NULL,
        until INTEGER NOT NULL, accepted INTEGER NOT NULL DEFAULT 0);
    `);
  }

  async check(id: number, isFresh = false): Promise<Access> {
    if (!this.find(id) && !this.isInvited(id)) {
      if (Date.now() < (this.turnedAway.get(id) ?? 0)) return { allowed: false, reason: "no_access" };
      if (!this.refreshing.has(id) && isOverLimit(this.strangers, 0, MOST_STRANGERS_A_MINUTE)) return { allowed: false, reason: "no_access" };
    }
    const outage = await this.refresh(id, isFresh);
    if (outage) return { allowed: false, reason: outage };
    const known = this.find(id);
    if (!known) return { allowed: false, reason: "no_access" };
    if (known.can_push) return { allowed: true, role: "push", login: known.login };
    const invitation = this.guests().find((guest) => guest.id === id);
    if (!invitation) return { allowed: false, reason: "no_access" };
    const inviterOutage = await this.refresh(invitation.added_by);
    if (inviterOutage) return { allowed: false, reason: inviterOutage };
    const current = this.guests().find((guest) => guest.id === id);
    if (!current) return { allowed: false, reason: "no_access" };
    return current.accepted ? { allowed: true, role: "guest", login: known.login } : { allowed: false, reason: "not_accepted" };
  }

  private isInvited(id: number): boolean {
    return this.guests().some((guest) => guest.id === id);
  }

  private async refresh(id: number, isFresh = false): Promise<Outage | undefined> {
    const known = this.find(id);
    if (known && !isFresh && Date.now() - known.checked_at < RECHECK_MS) return undefined;
    const running = this.refreshing.get(id);
    if (running && !isFresh) return running;
    const refresh = this.ask(id).finally(() => {
      if (this.refreshing.get(id) === refresh) this.refreshing.delete(id);
    });
    this.refreshing.set(id, refresh);
    return refresh;
  }

  private async ask(id: number): Promise<Outage | undefined> {
    const order = ++this.asked;
    try {
      const found = await this.app.findPusher(id);
      if ((this.answered.get(id) ?? 0) > order) return undefined;
      this.answered.set(id, order);
      if (found && (found.canPush || this.find(id) || this.isInvited(id))) {
        this.turnedAway.delete(id);
        this.sql.exec(
          `INSERT INTO people (id, login, can_push, checked_at) VALUES (?, ?, ?, ?)
           ON CONFLICT (id) DO UPDATE SET login = excluded.login, can_push = excluded.can_push, checked_at = excluded.checked_at`,
          id,
          found.login,
          found.canPush ? 1 : 0,
          Date.now(),
        );
        return undefined;
      }
      this.sql.exec("UPDATE people SET can_push = 0, checked_at = ? WHERE id = ?", Date.now(), id);
      if (this.turnedAway.size >= MOST_TURNED_AWAY) this.turnedAway.clear();
      this.turnedAway.set(id, Date.now() + TURNED_AWAY_MS);
      return undefined;
    } catch (error) {
      if (error instanceof NotInstalled) return "not_installed";
      if (!(error instanceof GitHubUnavailable)) throw error;
      console.error("github_unavailable", error.message);
      return "github_unavailable";
    }
  }

  private find(id: number): KnownPerson | undefined {
    return this.sql.exec<KnownPerson>("SELECT id, login, can_push, checked_at FROM people WHERE id = ?", id).toArray()[0];
  }

  personNamed(login: string): User | undefined {
    return this.sql
      .exec<{ id: number; login: string }>(
        `SELECT id, login FROM (SELECT id, login, checked_at FROM people WHERE can_push = 1
           UNION ALL SELECT id, login, 0 FROM guests WHERE until > ?2 AND accepted = 1)
         WHERE login = ?1 COLLATE NOCASE ORDER BY checked_at DESC LIMIT 1`,
        login,
        Date.now(),
      )
      .toArray()[0];
  }

  guests() {
    return this.sql
      .exec<{ id: number; login: string; added_by: number; added_by_login: string; until: number; accepted: number }>(
        `SELECT id, login, added_by, added_by_login, until, accepted FROM guests WHERE until > ?
           AND EXISTS (SELECT 1 FROM people WHERE people.id = guests.added_by AND can_push = 1)
         ORDER BY login`,
        Date.now(),
      )
      .toArray();
  }

  addGuest(user: User, by: User) {
    this.turnedAway.delete(user.id);
    this.sql.exec(
      `INSERT INTO guests (id, login, added_by, added_by_login, until) VALUES (?, ?, ?, ?, ?)
       ON CONFLICT (id) DO UPDATE SET login = excluded.login, added_by = excluded.added_by, added_by_login = excluded.added_by_login, until = excluded.until`,
      user.id,
      user.login,
      by.id,
      by.login,
      Date.now() + GUEST_MS,
    );
  }

  acceptInvitation(id: number) {
    this.sql.exec("UPDATE guests SET accepted = 1 WHERE id = ?", id);
  }

  removeGuest(id: number) {
    this.sql.exec("DELETE FROM guests WHERE id = ?", id);
  }

  forgetOld(): boolean {
    this.sql.exec("DELETE FROM guests WHERE until < ?", Date.now());
    this.sql.exec("DELETE FROM people WHERE checked_at < ?", Date.now() - UNUSED_MS);
    return this.sql.exec("SELECT 1 FROM people UNION SELECT 1 FROM guests LIMIT 1").toArray().length > 0;
  }
}
