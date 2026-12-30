import { mkdirSync } from "node:fs";
import { join } from "node:path";
import type { Remote, Storage } from "../../host.ts";
import { Database } from "./database.ts";

const IDLE_MS = 5 * 60_000;
const RETRY_MS = 60_000;

type Core = { alarm(): Promise<void> };
type Open<Of> = { core: Of; database: Database; calls: number; usedAt: number };
type Kind<Of> = { name: string; type: { prototype: Of }; create(storage: Storage): Of };

export class Objects<Of extends Core> {
  private readonly open = new Map<number, Open<Of>>();
  private readonly inAlarm = new Set<number>();
  private readonly folder: string;

  constructor(
    data: string,
    private readonly alarms: Database,
    private readonly kind: Kind<Of>,
  ) {
    this.folder = join(data, kind.name);
    mkdirSync(this.folder, { recursive: true, mode: 0o700 });
    alarms.exec("CREATE TABLE IF NOT EXISTS alarms (kind TEXT NOT NULL, id INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (kind, id))");
  }

  get(id: number): Remote<Of> {
    return new Proxy({} as Remote<Of>, {
      get: (_, name) =>
        typeof name === "string" && Object.hasOwn(this.kind.type.prototype, name) ? (...values: unknown[]) => this.call(id, name, values) : undefined,
    });
  }

  async runAlarms() {
    const due = this.alarms.exec<{ id: number; at: number }>("SELECT id, at FROM alarms WHERE kind = ? AND at <= ?", this.kind.name, Date.now()).toArray();
    for (const { id, at } of due) {
      this.inAlarm.add(id);
      try {
        await this.call(id, "alarm", []);
        this.alarms.exec("DELETE FROM alarms WHERE kind = ? AND id = ? AND at = ?", this.kind.name, id, at);
      } catch (error) {
        console.error("alarm_failed", this.kind.name, id, error);
        this.setAlarm(id, Date.now() + RETRY_MS);
      } finally {
        this.inAlarm.delete(id);
      }
    }
  }

  closeIdle(before = Date.now() - IDLE_MS) {
    for (const [id, { database, calls, usedAt }] of this.open) {
      if (calls || usedAt > before) continue;
      this.open.delete(id);
      database.close();
    }
  }

  close() {
    for (const { database } of this.open.values()) database.close();
    this.open.clear();
  }

  private async call(id: number, name: string, values: unknown[]): Promise<unknown> {
    const object = this.open.get(id) ?? this.start(id);
    object.calls += 1;
    try {
      return structuredClone(await (object.core as Record<string, any>)[name](...structuredClone(values)));
    } finally {
      object.calls -= 1;
      object.usedAt = Date.now();
      if (!object.calls && !object.database.isOnDisk) this.open.delete(id);
    }
  }

  private start(id: number): Open<Of> {
    if (!Number.isSafeInteger(id) || id < 0) throw new Error("An ID has to be a whole number");
    const database = new Database(join(this.folder, `${id}.sqlite`));
    const core = this.kind.create({
      id,
      sql: database,
      transaction: (act) => database.transaction(act),
      alarm: async () => this.alarmOf(id),
      setAlarm: async (at) => this.setAlarm(id, at),
      clear: async () => database.clear(),
    });
    const object = { core, database, calls: 0, usedAt: Date.now() };
    this.open.set(id, object);
    return object;
  }

  private alarmOf(id: number): number | null {
    const [alarm] = this.alarms.exec<{ at: number }>("SELECT at FROM alarms WHERE kind = ? AND id = ?", this.kind.name, id).toArray();
    return !alarm || (this.inAlarm.has(id) && alarm.at <= Date.now()) ? null : alarm.at;
  }

  private setAlarm(id: number, at: number) {
    this.alarms.exec("INSERT OR REPLACE INTO alarms (kind, id, at) VALUES (?, ?, ?)", this.kind.name, id, at);
  }
}
