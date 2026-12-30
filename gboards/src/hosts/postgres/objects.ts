import { randomUUID } from "node:crypto";
import type { Remote, Storage } from "../../host.ts";
import { MemoryDatabase } from "./memory_database.ts";
import type { Query } from "./query.ts";

const MOST_KEPT = 200;
const MOST_TRIES = 10;
const RETRY_MS = 60_000;
const MOST_ALARMS_AT_ONCE = 100;

type Core = { alarm(): Promise<void>; reload(): void };
type Kind<Of> = { name: string; type: { prototype: Of }; create(storage: Storage): Of };
type Kept<Of> = { core: Of; database: MemoryDatabase; version: string | null; alarmAt: number | null; savedAlarmAt: number | null; isLoaded: boolean; calls: number; last: Promise<unknown> };
type Saved = { version: string; data: Uint8Array | null; alarm_at: string | number | null };

export class PostgresObjects<Of extends Core> {
  private readonly kept = new Map<number, Kept<Of>>();

  constructor(
    private readonly query: Query,
    private readonly kind: Kind<Of>,
  ) {}

  get(id: number): Remote<Of> {
    return new Proxy({} as Remote<Of>, {
      get: (_, name) =>
        typeof name === "string" && Object.hasOwn(this.kind.type.prototype, name) ? (...values: unknown[]) => this.call(id, name, values) : undefined,
    });
  }

  async runAlarms(until: number) {
    while (Date.now() < until) {
      const due = await this.query<{ id: string }>("SELECT id FROM gboards_objects WHERE kind = $1 AND alarm_at <= $2 ORDER BY alarm_at LIMIT $3", [this.kind.name, Date.now(), MOST_ALARMS_AT_ONCE]);
      if (!due.length) return;
      for (const { id } of due) await this.runDue(Number(id));
    }
  }

  private async runDue(id: number) {
    try {
      await this.inTurn(id, (kept) => this.change(id, kept, async () => undefined));
    } catch (error) {
      console.error("alarm_failed", this.kind.name, id, error);
      await this.query("UPDATE gboards_objects SET alarm_at = $3 WHERE kind = $1 AND id = $2", [this.kind.name, id, Date.now() + RETRY_MS]);
    }
  }

  private call(id: number, name: string, values: unknown[]): Promise<unknown> {
    return this.inTurn(id, (kept) => this.change(id, kept, async () => structuredClone(await (kept.core as Record<string, any>)[name](...structuredClone(values)))));
  }

  private async inTurn<T>(id: number, act: (kept: Kept<Of>) => Promise<T>): Promise<T> {
    if (!Number.isSafeInteger(id) || id < 0) throw new Error("An ID has to be a whole number");
    const kept = this.kept.get(id) ?? this.start(id);
    kept.calls += 1;
    const turn = kept.last.then(() => act(kept));
    kept.last = turn.catch(() => undefined);
    try {
      return await turn;
    } finally {
      kept.calls -= 1;
      if (!kept.calls && kept.version === null) this.kept.delete(id);
      this.forgetSome();
    }
  }

  private async change<T>(id: number, kept: Kept<Of>, act: () => Promise<T>): Promise<T> {
    for (let tries = 1; tries <= MOST_TRIES; tries++) {
      await this.load(id, kept);
      if (kept.alarmAt !== null && kept.alarmAt <= Date.now()) {
        await this.runAlarm(id, kept);
        await this.save(id, kept);
        if (!kept.isLoaded) await this.load(id, kept);
      }
      let result: { value: T } | { error: unknown };
      try {
        result = { value: await act() };
      } catch (error) {
        result = { error };
      }
      if (await this.save(id, kept)) {
        if ("error" in result) throw result.error;
        return result.value;
      }
      await new Promise((resolve) => setTimeout(resolve, Math.random() * 20 * tries));
    }
    throw new Error(`${this.kind.name} ${id} changed too often elsewhere`);
  }

  private async runAlarm(id: number, kept: Kept<Of>) {
    kept.alarmAt = null;
    try {
      await kept.core.alarm();
    } catch (error) {
      console.error("alarm_failed", this.kind.name, id, error);
      kept.alarmAt = Date.now() + RETRY_MS;
    }
  }

  private async load(id: number, kept: Kept<Of>) {
    const [saved] = await this.query<Saved>(
      "SELECT version, alarm_at, CASE WHEN version = $3 THEN NULL ELSE data END AS data FROM gboards_objects WHERE kind = $1 AND id = $2",
      [this.kind.name, id, kept.isLoaded ? kept.version : null],
    );
    if (kept.isLoaded && (saved?.version ?? null) === kept.version) return;
    kept.isLoaded = false;
    kept.database.load(saved?.data ?? undefined);
    kept.core.reload();
    kept.database.markSaved();
    kept.version = saved?.version ?? null;
    kept.alarmAt = kept.savedAlarmAt = saved?.alarm_at == null ? null : Number(saved.alarm_at);
    kept.isLoaded = true;
  }

  private async save(id: number, kept: Kept<Of>): Promise<boolean> {
    if (!kept.database.isCleared && !kept.database.hasChanged && kept.alarmAt === kept.savedAlarmAt) return true;
    kept.isLoaded = false;
    if (kept.database.isCleared) return this.remove(id, kept);
    const version = randomUUID();
    const saved = await this.query(
      kept.version === null
        ? "INSERT INTO gboards_objects (kind, id, version, data, alarm_at) VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING RETURNING version"
        : "UPDATE gboards_objects SET version = $3, data = $4, alarm_at = $5 WHERE kind = $1 AND id = $2 AND version = $6 RETURNING version",
      [this.kind.name, id, version, kept.database.save(), kept.alarmAt, ...(kept.version === null ? [] : [kept.version])],
    );
    if (!saved.length) return false;
    kept.database.markSaved();
    kept.savedAlarmAt = kept.alarmAt;
    kept.version = version;
    kept.isLoaded = true;
    return true;
  }

  private async remove(id: number, kept: Kept<Of>): Promise<boolean> {
    if (kept.version !== null) {
      const removed = await this.query("DELETE FROM gboards_objects WHERE kind = $1 AND id = $2 AND version = $3 RETURNING version", [this.kind.name, id, kept.version]);
      if (!removed.length) return false;
    }
    kept.version = null;
    return true;
  }

  private start(id: number): Kept<Of> {
    const database = new MemoryDatabase();
    const kept: Kept<Of> = { core: undefined!, database, version: null, alarmAt: null, savedAlarmAt: null, isLoaded: false, calls: 0, last: Promise.resolve() };
    kept.core = this.kind.create({
      id,
      sql: database,
      transaction: (act) => database.transaction(act),
      alarm: async () => kept.alarmAt,
      setAlarm: async (at) => void (kept.alarmAt = at),
      clear: async () => database.clear(),
    });
    this.kept.set(id, kept);
    return kept;
  }

  private forgetSome() {
    if (this.kept.size <= MOST_KEPT) return;
    for (const [id, { calls }] of this.kept) {
      if (calls) continue;
      this.kept.delete(id);
      if (this.kept.size <= MOST_KEPT) return;
    }
  }
}
