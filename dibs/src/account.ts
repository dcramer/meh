import { credentials, type Env, isBlockedAccount, isBlockedRepository, type Person } from "./env.ts";
import { findRepository, GitHubUnavailable, type Listing, type Repository, type User } from "./github.ts";
import type { Core, Storage } from "./host.ts";
import { type Counts, isOverLimit } from "./limits.ts";
import { sha256 } from "./text.ts";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const FRESH_MS = 10 * MINUTE;
export const SESSION_MS = 30 * DAY;
const UNUSED_MS = 40 * DAY;
const LOOKUP_MS = 10 * MINUTE;
const UNCONFIRMED_LOOKUP_MS = MINUTE / 2;
const MOST_KEPT_LOOKUPS = 200;
const MOST_CALLS_A_MINUTE = 120;
const MOST_LOOKUPS_A_MINUTE = 20;
const MOST_LOOKUPS_AN_HOUR = 150;
const MOST_WAITS_A_MINUTE = 6;
const MOST_WAITS_A_DAY = 200;
const MOST_SESSIONS = 20;
const MOST_REPOSITORIES = 500;

type Lookup = { startedAt: number; until: number; found: Promise<Repository | null>; id?: number };
export type Session = { person: Person; login: string; isFresh: boolean };

export class Account implements Core {
  private readonly sql;
  private readonly lookups = new Map<string, Lookup>();
  private readonly calls: Counts = new Map();
  private isKept = false;

  constructor(
    private readonly storage: Storage,
    private readonly env: Env,
  ) {
    this.sql = storage.sql;
    this.reload();
  }

  reload() {
    this.isKept = this.sql.exec("SELECT 1 FROM sqlite_master WHERE name = 'account'").toArray().length > 0;
  }

  async signIn(user: User, { repositories, isComplete }: Listing, startedAt: number): Promise<Person | undefined> {
    this.keep();
    const now = Date.now();
    if ((this.find()?.signed_out_at ?? 0) >= startedAt) return undefined;
    const generation = this.storage.transaction(() => {
      this.sql.exec(
        `INSERT INTO account (id, login, generation, used_at) VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT (id) DO UPDATE SET login = excluded.login, used_at = excluded.used_at`,
        user.id,
        user.login,
        now,
      );
      if (isComplete) this.sql.exec("UPDATE repositories SET is_listed = 0");
      for (const { id, name } of repositories.slice(0, MOST_REPOSITORIES)) this.keepRepository(id, name, true);
      this.sql.exec("DELETE FROM repositories WHERE is_listed = 0 AND used_at = 0");
      return this.find()!.generation;
    });
    if ((await this.storage.alarm()) === null) await this.storage.setAlarm(now + DAY);
    return { id: user.id, generation };
  }

  async isSignedIn(generation: number): Promise<boolean> {
    const account = this.find();
    if (!account || account.generation !== generation || isBlockedAccount(this.env, this.storage.id)) return false;
    if (Date.now() - account.used_at > DAY) this.sql.exec("UPDATE account SET used_at = ?", Date.now());
    return true;
  }

  async signOut() {
    if (!this.isKept) return;
    this.storage.transaction(() => {
      this.sql.exec("UPDATE account SET generation = generation + 1, signed_out_at = ?", Date.now());
      this.sql.exec("DELETE FROM sessions");
    });
  }

  async openSession(generation: number): Promise<string | undefined> {
    const token = `${this.storage.id}.${crypto.randomUUID()}${crypto.randomUUID()}`;
    const hash = await sha256(token);
    if (this.find()?.generation !== generation) return undefined;
    this.sql.exec("INSERT INTO sessions (hash, opened_at) VALUES (?, ?)", hash, Date.now());
    this.sql.exec("DELETE FROM sessions WHERE hash NOT IN (SELECT hash FROM sessions ORDER BY opened_at DESC LIMIT ?)", MOST_SESSIONS);
    return token;
  }

  async session(token: string): Promise<Session | undefined> {
    const hash = await sha256(token);
    const account = this.find();
    if (!account) return undefined;
    const [session] = this.sql.exec<{ opened_at: number }>("SELECT opened_at FROM sessions WHERE hash = ? AND opened_at > ?", hash, Date.now() - SESSION_MS).toArray();
    if (!session || !(await this.isSignedIn(account.generation))) return undefined;
    return { person: { id: account.id, generation: account.generation }, login: account.login, isFresh: Date.now() - session.opened_at < FRESH_MS };
  }

  async sessionAt(token: string, repository: string): Promise<{ session: Session; found: Repository | "unavailable" | "too_often" | null } | undefined> {
    const session = await this.session(token);
    return session && { session, found: await this.findRepository(repository) };
  }

  async closeSession(token: string) {
    const hash = await sha256(token);
    if (this.isKept) this.sql.exec("DELETE FROM sessions WHERE hash = ?", hash);
  }

  async mayWait(): Promise<boolean> {
    return this.isWithin("waits", MOST_WAITS_A_MINUTE, MINUTE) && this.isWithin("waits_today", MOST_WAITS_A_DAY, DAY);
  }

  async findRepository(name: string): Promise<Repository | "unavailable" | "too_often" | null> {
    if (isOverLimit(this.calls, 0, MOST_CALLS_A_MINUTE)) return "too_often";
    const key = name.toLowerCase();
    const known = this.lookups.get(key);
    const isKnown = known && Date.now() < known.until;
    if (!isKnown && !(this.isWithin("lookups", MOST_LOOKUPS_A_MINUTE, MINUTE) && this.isWithin("lookups_an_hour", MOST_LOOKUPS_AN_HOUR, HOUR))) return "too_often";
    if (!isKnown && this.lookups.size >= MOST_KEPT_LOOKUPS) this.lookups.clear();
    const lookup: Lookup = isKnown ? known : { startedAt: Date.now(), until: Date.now() + UNCONFIRMED_LOOKUP_MS, found: findRepository(credentials(this.env), name) };
    this.lookups.set(key, lookup);
    try {
      const found = await lookup.found;
      lookup.id = found?.id;
      if (found && this.uses(found.id)) lookup.until = Math.max(lookup.until, lookup.startedAt + LOOKUP_MS);
      return found && isBlockedRepository(this.env, found.id) ? null : found;
    } catch (error) {
      if (this.lookups.get(key) === lookup) this.lookups.delete(key);
      if (!(error instanceof GitHubUnavailable)) throw error;
      console.error("github_unavailable", error.message);
      return "unavailable";
    }
  }

  async login(): Promise<string | undefined> {
    return this.find()?.login;
  }

  async repositories(): Promise<Repository[]> {
    if (!this.isKept) return [];
    return this.sql.exec<{ id: number; name: string }>("SELECT id, name FROM repositories ORDER BY used_at DESC, name COLLATE NOCASE").toArray();
  }

  async lists(repository: number): Promise<boolean> {
    return this.isKept && this.sql.exec("SELECT 1 FROM repositories WHERE id = ? AND is_listed = 1", repository).toArray().length > 0;
  }

  async useRepository(id: number, name: string) {
    if (!this.isKept) return;
    for (const lookup of this.lookups.values())
      if (lookup.id === id) lookup.until = Math.max(lookup.until, lookup.startedAt + LOOKUP_MS);
    const [known] = this.sql.exec<{ name: string; used_at: number }>("SELECT name, used_at FROM repositories WHERE id = ?", id).toArray();
    if (known?.name === name && Date.now() - known.used_at < DAY) return;
    this.keepRepository(id, name, false);
    this.sql.exec("UPDATE repositories SET used_at = ? WHERE id = ?", Date.now(), id);
  }

  async forgetRepository(id: number) {
    if (this.isKept) this.sql.exec("DELETE FROM repositories WHERE id = ?", id);
  }

  async alarm() {
    const account = this.find();
    if (!account || Date.now() - account.used_at > UNUSED_MS) {
      this.isKept = false;
      await this.storage.clear();
      return;
    }
    this.sql.exec("DELETE FROM sessions WHERE opened_at < ?", Date.now() - SESSION_MS);
    this.sql.exec("DELETE FROM repositories WHERE is_listed = 0 AND used_at < ?", Date.now() - UNUSED_MS);
    await this.storage.setAlarm(Date.now() + DAY);
  }

  private keep() {
    if (this.isKept) return;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS account (id INTEGER PRIMARY KEY, login TEXT NOT NULL, generation INTEGER NOT NULL, used_at INTEGER NOT NULL,
        signed_out_at INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS sessions (hash TEXT PRIMARY KEY, opened_at INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS repositories (
        id INTEGER PRIMARY KEY, name TEXT NOT NULL, is_listed INTEGER NOT NULL, used_at INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS limits (kind TEXT PRIMARY KEY, since INTEGER NOT NULL, count INTEGER NOT NULL);
    `);
    this.isKept = true;
  }

  private isWithin(kind: string, most: number, period: number): boolean {
    if (!this.isKept) return false;
    const now = Date.now();
    const { count } = this.sql
      .exec<{ count: number }>(
        `INSERT INTO limits (kind, since, count) VALUES (?1, ?2, 1)
         ON CONFLICT (kind) DO UPDATE SET count = iif(since <= ?3, 1, count + 1), since = iif(since <= ?3, ?2, since)
         RETURNING count`,
        kind,
        now,
        now - period,
      )
      .one();
    return count <= most;
  }

  private uses(repository: number): boolean {
    return this.isKept && this.sql.exec("SELECT 1 FROM repositories WHERE id = ? AND used_at > 0", repository).toArray().length > 0;
  }

  private keepRepository(id: number, name: string, isListed: boolean) {
    this.sql.exec(
      `INSERT INTO repositories (id, name, is_listed) VALUES (?1, ?2, ?3)
       ON CONFLICT (id) DO UPDATE SET name = excluded.name, is_listed = max(is_listed, excluded.is_listed)`,
      id,
      name,
      isListed ? 1 : 0,
    );
  }

  private find(): { id: number; login: string; generation: number; used_at: number; signed_out_at: number } | undefined {
    if (!this.isKept) return undefined;
    return this.sql.exec<{ id: number; login: string; generation: number; used_at: number; signed_out_at: number }>("SELECT * FROM account").toArray()[0];
  }
}
