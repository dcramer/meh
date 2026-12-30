import { GitHubUnavailable, NotInstalled, type RepositoryApp, type User } from "./github.ts";
import { type Counts, isOverLimit } from "./limits.ts";
import type { Sql } from "./host.ts";

const RECHECK_MS = 5 * 60_000;
export const GUEST_MS = 30 * 24 * 60 * 60_000;
const UNUSED_MS = 40 * 24 * 60 * 60_000;
const TURNED_AWAY_MS = 60_000;
const MOST_TURNED_AWAY = 1_000;
const MOST_STRANGERS_A_MINUTE = 10;
const MOST_GUESTS = 50;
const MOST_GUESTS_EACH = 20;

export type Role = "admin" | "push" | "guest";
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
    private readonly isExpected: (id: number) => Promise<boolean>,
  ) {}

  createTables() {
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS people (
        id INTEGER PRIMARY KEY, login TEXT NOT NULL, can_push INTEGER NOT NULL, checked_at INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS admins (id INTEGER PRIMARY KEY);
      CREATE TABLE IF NOT EXISTS guests (
        id INTEGER PRIMARY KEY, login TEXT NOT NULL, added_by INTEGER NOT NULL, added_by_login TEXT NOT NULL,
        until INTEGER NOT NULL, accepted INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS blocked (id INTEGER PRIMARY KEY, login TEXT NOT NULL, by_login TEXT NOT NULL, at INTEGER NOT NULL);
    `);
  }

  async check(id: number, isFresh = false): Promise<Access> {
    if (this.isBlocked(id)) return { allowed: false, reason: "no_access" };
    if (!this.find(id) && !this.isInvited(id)) {
      if (Date.now() < (this.turnedAway.get(id) ?? 0)) return { allowed: false, reason: "no_access" };
      if (!this.refreshing.has(id) && isOverLimit(this.strangers, 0, MOST_STRANGERS_A_MINUTE) && !(await this.isExpected(id))) return { allowed: false, reason: "no_access" };
    }
    const outage = await this.refresh(id, isFresh);
    if (outage) return { allowed: false, reason: outage };
    const known = this.find(id);
    if (!known) return { allowed: false, reason: "no_access" };
    if (known.can_push) return { allowed: true, role: this.isAdmin(id) ? "admin" : "push", login: known.login };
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
        this.sql.exec(found.isAdmin ? "INSERT OR IGNORE INTO admins (id) VALUES (?)" : "DELETE FROM admins WHERE id = ?", id);
        return undefined;
      }
      this.sql.exec("UPDATE people SET can_push = 0, checked_at = ? WHERE id = ?", Date.now(), id);
      this.sql.exec("DELETE FROM admins WHERE id = ?", id);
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

  private isAdmin(id: number): boolean {
    return this.sql.exec("SELECT 1 FROM admins WHERE id = ?", id).toArray().length > 0;
  }

  private isBlocked(id: number): boolean {
    return this.sql.exec("SELECT 1 FROM blocked WHERE id = ?", id).toArray().length > 0;
  }

  blocked() {
    return this.sql.exec<{ id: number; login: string; by_login: string; at: number }>("SELECT * FROM blocked ORDER BY login COLLATE NOCASE").toArray();
  }

  async renew(id: number): Promise<boolean> {
    return !(await this.refresh(id, true));
  }

  block(user: User, by: User): "blocked" | "is_admin" {
    if (this.isAdmin(user.id)) return "is_admin";
    this.sql.exec("INSERT OR REPLACE INTO blocked (id, login, by_login, at) VALUES (?, ?, ?, ?)", user.id, this.find(user.id)?.login ?? user.login, by.login, Date.now());
    return "blocked";
  }

  removeWithGuests(people: number[]): number[] {
    const these = JSON.stringify(people);
    const guests = this.sql
      .exec<{ id: number }>("SELECT id FROM guests WHERE accepted = 1 AND added_by IN (SELECT value FROM json_each(?)) AND id NOT IN (SELECT id FROM people WHERE can_push > 0)", these)
      .toArray();
    this.sql.exec("DELETE FROM guests WHERE id IN (SELECT value FROM json_each(?1)) OR added_by IN (SELECT value FROM json_each(?1))", these);
    return [...people, ...guests.map(({ id }) => id)];
  }

  unblock(id: number) {
    this.sql.exec("DELETE FROM blocked WHERE id = ?", id);
  }

  private find(id: number): KnownPerson | undefined {
    return this.sql.exec<KnownPerson>("SELECT id, login, can_push, checked_at FROM people WHERE id = ?", id).toArray()[0];
  }

  personNamed(login: string): User | undefined {
    return this.sql
      .exec<{ id: number; login: string }>(
        `SELECT id, login FROM (SELECT id, login, checked_at FROM people WHERE can_push > 0
           UNION ALL SELECT id, login, 0 FROM guests WHERE until > ?2 AND accepted = 1)
         WHERE login = ?1 COLLATE NOCASE AND id NOT IN (SELECT id FROM blocked) ORDER BY checked_at DESC LIMIT 1`,
        login,
        Date.now(),
      )
      .toArray()[0];
  }

  guests() {
    return this.sql
      .exec<{ id: number; login: string; added_by: number; added_by_login: string; until: number; accepted: number }>(
        `SELECT id, login, added_by, added_by_login, until, accepted FROM guests WHERE until > ?
           AND EXISTS (SELECT 1 FROM people WHERE people.id = guests.added_by AND can_push > 0)
         ORDER BY login`,
        Date.now(),
      )
      .toArray();
  }

  addGuest(user: User, by: User): "added" | "too_many" | "is_blocked" {
    if (this.isBlocked(user.id)) return "is_blocked";
    const others = this.guests().filter((guest) => guest.id !== user.id);
    if (others.length >= MOST_GUESTS || others.filter((guest) => guest.added_by === by.id).length >= MOST_GUESTS_EACH) return "too_many";
    this.turnedAway.delete(user.id);
    const first = this.guests().find((guest) => guest.id === user.id);
    this.sql.exec(
      `INSERT INTO guests (id, login, added_by, added_by_login, until) VALUES (?, ?, ?, ?, ?)
       ON CONFLICT (id) DO UPDATE SET login = excluded.login, added_by = excluded.added_by, added_by_login = excluded.added_by_login, until = excluded.until`,
      user.id,
      user.login,
      first?.added_by ?? by.id,
      first?.added_by_login ?? by.login,
      Date.now() + GUEST_MS,
    );
    return "added";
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
    this.sql.exec("DELETE FROM admins WHERE id NOT IN (SELECT id FROM people)");
    return this.sql.exec("SELECT 1 FROM people UNION SELECT 1 FROM guests UNION SELECT 1 FROM blocked LIMIT 1").toArray().length > 0;
  }
}
