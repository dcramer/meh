import { randomBytes } from "node:crypto";
import type { Pool } from "pg";
import type { DatabaseSettings } from "../config.ts";
import { randomId } from "../crypto.ts";
import { checkConnection, type Database, lockFor, migrate, postgres } from "../database.ts";
import { logFailure, ReportableError } from "../log.ts";
import type { MessageBus, MessageListener, Subscription } from "../message_bus.ts";
import { type Listen, type NotificationClient, postgresNotifications } from "./notifications.ts";
import { TopicCipher } from "./topic_cipher.ts";

export const HEARTBEAT_MS = 10_000;
export const LONGEST_OUTAGE_MS = 10_000;
const LONGEST_SILENCE_MS = 2 * HEARTBEAT_MS;
const INSTANCE_SECONDS = 30;
const MESSAGE_SECONDS = 30;
const HEARTBEATS_PER_CLEANUP = 6;
const FIRST_RETRY_MS = 100;
const LONGEST_RETRY_MS = 2_000;
const LONGEST_NOTIFICATION_MS = 5_000;
const MESSAGES_AT_ONCE = 8;

const SCHEMA_LOCK = 7_433_003;
const MIGRATIONS = [
  `
  CREATE TABLE suspended_accounts (
    name text PRIMARY KEY,
    sealed bytea NOT NULL,
    suspended_at timestamptz NOT NULL DEFAULT now()
  );
  CREATE UNLOGGED TABLE instances (
    id text PRIMARY KEY,
    expires_at timestamptz NOT NULL
  );
  CREATE UNLOGGED TABLE listeners (
    topic text NOT NULL,
    subscription text NOT NULL,
    instance text NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
    PRIMARY KEY (topic, subscription)
  );
  CREATE INDEX listeners_subscription ON listeners (subscription);
  CREATE INDEX listeners_instance ON listeners (instance);
  CREATE UNLOGGED TABLE messages (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    instance text NOT NULL,
    topic text NOT NULL,
    sealed bytea NOT NULL,
    expires_at timestamptz NOT NULL
  ) WITH (
    autovacuum_vacuum_scale_factor = 0,
    autovacuum_vacuum_threshold = 500,
    toast.autovacuum_vacuum_scale_factor = 0,
    toast.autovacuum_vacuum_threshold = 5000
  );
  ALTER TABLE messages ALTER COLUMN sealed SET STORAGE EXTERNAL;
  CREATE INDEX messages_instance ON messages (instance, id);
  CREATE INDEX messages_expires_at ON messages (expires_at);
  CREATE UNLOGGED TABLE counters (
    name text PRIMARY KEY,
    count integer NOT NULL,
    expires_at timestamptz NOT NULL
  );
  CREATE INDEX counters_expires_at ON counters (expires_at);
  CREATE UNLOGGED TABLE leases (
    holder text NOT NULL,
    id text NOT NULL,
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (holder, id)
  );
  CREATE INDEX leases_expires_at ON leases (expires_at);
  `,
];
const EXPIRING_TABLES = ["messages", "counters", "leases", "instances"];
const CHANNEL_PREFIX = "webhook_relay_";

interface LocalSubscription {
  topics: ReadonlyMap<string, string>;
  listener: MessageListener;
}

export async function connectPostgres({ url, directUrl, encryptionSecret }: DatabaseSettings, onPool?: (pool: Pool) => void): Promise<PostgresMessageBus> {
  const database = postgres(url, onPool);
  try {
    return await PostgresMessageBus.connect(database, postgresNotifications(directUrl), encryptionSecret);
  } catch (error) {
    await database.close();
    throw error;
  }
}

export class PostgresMessageBus implements MessageBus {
  readonly #database: Database;
  readonly #listen: Listen;
  readonly #cipher: TopicCipher;
  readonly #instance = randomBytes(16).toString("hex");
  readonly #subscriptions = new Map<string, LocalSubscription>();
  readonly #unreleased = new Set<string>();
  readonly #interrupted = new Set<() => void>();
  readonly #heartbeat: NodeJS.Timeout;
  #client: NotificationClient | undefined;
  #connecting: Promise<void> | undefined;
  #outage: NodeJS.Timeout | undefined;
  #retry: NodeJS.Timeout | undefined;
  #retryMs = FIRST_RETRY_MS;
  #receiveRetry: NodeJS.Timeout | undefined;
  #receiveRetryMs = FIRST_RETRY_MS;
  #read: string[] = [];
  #lastHeardAtMs = 0;
  #heartbeats = 0;
  #isBeating = false;
  #isRegistered = false;
  #isReceiving = false;
  #hasMessages = false;
  #isClosed = false;

  private constructor(database: Database, listen: Listen, secret: string) {
    this.#database = database;
    this.#listen = listen;
    this.#cipher = new TopicCipher(secret);
    this.#heartbeat = setInterval(() => void this.#beat(), HEARTBEAT_MS).unref();
  }

  static async connect(database: Database, listen: Listen, secret: string): Promise<PostgresMessageBus> {
    await migrate(database, SCHEMA_LOCK, "webhook_relay_schema_version", MIGRATIONS);
    const bus = new PostgresMessageBus(database, listen, secret);
    try {
      await bus.#connected();
      return bus;
    } catch (error) {
      await bus.close();
      throw error;
    }
  }

  onInterrupted(listener: () => void): () => void {
    const own = (): void => listener();
    this.#interrupted.add(own);
    return () => void this.#interrupted.delete(own);
  }

  async subscribe(topics: readonly string[], listener: MessageListener): Promise<Subscription> {
    await this.#connected();
    const id = randomId();
    const names = new Map(topics.map((topic) => [this.#cipher.nameOf(topic), topic]));
    this.#subscriptions.set(id, { topics: names, listener });
    const unsubscribe = (): Promise<void> => {
      this.#subscriptions.delete(id);
      this.#unreleased.add(id);
      return this.#release([id]);
    };
    try {
      await this.#database.query("INSERT INTO listeners (topic, subscription, instance) SELECT unnest($1::text[]), $2, $3", [[...names.keys()], id, this.#instance]);
    } catch (error) {
      void unsubscribe().catch((failure) => logFailure("unsubscribe_failed", failure));
      throw error;
    }
    return { unsubscribe };
  }

  async publish(topic: string, message: string, expiresInSeconds = MESSAGE_SECONDS): Promise<number> {
    const sent = await this.#database.query(
      `WITH receivers AS (
         SELECT DISTINCT instances.id FROM listeners JOIN instances ON instances.id = listeners.instance
         WHERE listeners.topic = $1 AND instances.expires_at > now()
       ), sent AS (
         INSERT INTO messages (instance, topic, sealed, expires_at)
         SELECT id, $1, $2::bytea, now() + make_interval(secs => $3) FROM receivers
         RETURNING instance
       )
       SELECT pg_notify($4 || instance, '') FROM sent`,
      [this.#cipher.nameOf(topic), this.#cipher.seal(topic, message), expiresInSeconds, CHANNEL_PREFIX],
    );
    return sent.length;
  }

  async hasSubscribers(topic: string): Promise<boolean> {
    await this.#connected();
    const found = await this.#database.query(
      "SELECT 1 FROM listeners JOIN instances ON instances.id = listeners.instance WHERE listeners.topic = $1 AND instances.expires_at > now() LIMIT 1",
      [this.#cipher.nameOf(topic)],
    );
    return found.length > 0;
  }

  async increment(counter: string, windowSeconds: number): Promise<number> {
    const [row] = await this.#database.query<{ count: number }>(
      `INSERT INTO counters (name, count, expires_at) VALUES ($1, 1, now() + make_interval(secs => $2))
       ON CONFLICT (name) DO UPDATE SET
         count = CASE WHEN counters.expires_at <= now() THEN 1 ELSE counters.count + 1 END,
         expires_at = CASE WHEN counters.expires_at <= now() THEN EXCLUDED.expires_at ELSE counters.expires_at END
       RETURNING count`,
      [this.#cipher.nameOf(counter), windowSeconds],
    );
    return row!.count;
  }

  async acquireLease(holder: string, leaseId: string, seconds: number): Promise<string[]> {
    const name = this.#cipher.nameOf(holder);
    return this.#database.transaction(async (query) => {
      await lockFor(query, name);
      await query("INSERT INTO leases (holder, id, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3)) ON CONFLICT (holder, id) DO UPDATE SET expires_at = EXCLUDED.expires_at", [name, leaseId, seconds]);
      const leases = await query<{ id: string }>("SELECT id FROM leases WHERE holder = $1 AND (expires_at > now() OR id = $2)", [name, leaseId]);
      return leases.map(({ id }) => id);
    });
  }

  async renewLease(holder: string, leaseId: string, seconds: number, mostLeases: number): Promise<boolean> {
    const renewed = await this.#database.query(
      `INSERT INTO leases (holder, id, expires_at)
       SELECT $1, $2, now() + make_interval(secs => $3)
       WHERE (SELECT count(*) FROM leases WHERE holder = $1 AND id COLLATE "C" > $2 AND expires_at > now()) < $4
       ON CONFLICT (holder, id) DO UPDATE SET expires_at = EXCLUDED.expires_at
       RETURNING id`,
      [this.#cipher.nameOf(holder), leaseId, seconds, mostLeases],
    );
    return renewed.length > 0;
  }

  async releaseLease(holder: string, leaseId: string): Promise<void> {
    await this.#database.query("DELETE FROM leases WHERE holder = $1 AND id = $2", [this.#cipher.nameOf(holder), leaseId]);
  }

  async findSuspensions(names: readonly string[]): Promise<(string | undefined)[]> {
    const sealedNames = names.map((name) => this.#cipher.nameOf(name));
    const rows = await this.#database.query<{ name: string; sealed: Uint8Array }>("SELECT name, sealed FROM suspended_accounts WHERE name = ANY($1::text[])", [sealedNames]);
    const found = new Map(rows.map(({ name, sealed }) => [name, sealed]));
    return names.map((name, index) => {
      const sealed = found.get(sealedNames[index]!);
      return sealed && this.#cipher.open(name, sealed);
    });
  }

  async saveSuspension(name: string, suspension: string): Promise<void> {
    await this.#database.query("INSERT INTO suspended_accounts (name, sealed) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET sealed = EXCLUDED.sealed", [
      this.#cipher.nameOf(name),
      this.#cipher.seal(name, suspension),
    ]);
  }

  async deleteSuspensions(names: readonly string[]): Promise<void> {
    await this.#database.query("DELETE FROM suspended_accounts WHERE name = ANY($1::text[])", [names.map((name) => this.#cipher.nameOf(name))]);
  }

  async ping(): Promise<void> {
    const checkListening = async (): Promise<void> => {
      await this.#connected();
      const client = this.#client;
      if (!client) throw new ReportableError("The connection for notifications was lost");
      try {
        await client.check();
      } catch (error) {
        this.#lose(client, error);
        throw error;
      }
    };
    await Promise.all([checkConnection(this.#database), checkListening()]);
  }

  async cleanUp(): Promise<void> {
    await this.#database.transaction(async (query) => {
      await lockFor(query, "webhook-relay-cleanup");
      for (const table of EXPIRING_TABLES) await query(`DELETE FROM ${table} WHERE expires_at <= now()`);
    });
  }

  async close(): Promise<void> {
    this.#isClosed = true;
    clearInterval(this.#heartbeat);
    for (const timer of [this.#outage, this.#retry, this.#receiveRetry]) clearTimeout(timer);
    this.#client?.close();
    this.#client = undefined;
    this.#subscriptions.clear();
    await this.#database.query("DELETE FROM instances WHERE id = $1", [this.#instance]).catch((error) => logFailure("close_failed", error));
  }

  async #connected(): Promise<void> {
    if (this.#client && Date.now() - this.#lastHeardAtMs > LONGEST_SILENCE_MS) this.#lose(this.#client, new ReportableError("The instance was paused"));
    if (this.#client) return;
    this.#connecting ??= this.#connect().finally(() => {
      this.#connecting = undefined;
    });
    await this.#connecting;
  }

  async #connect(): Promise<void> {
    if (this.#isClosed) throw new ReportableError("The message bus is closed");
    let client: NotificationClient | undefined;
    let lost: Error | undefined;
    const notified = Promise.withResolvers<void>();
    client = await this.#listen(CHANNEL_PREFIX + this.#instance, {
      onNotification: () => {
        notified.resolve();
        this.#lastHeardAtMs = Date.now();
        this.#receive();
      },
      onLost: (error = new ReportableError("The connection for notifications was closed")) => {
        lost ??= error;
        if (client) this.#lose(client, error);
      },
    });
    try {
      await this.#register();
      await this.#checkNotified(notified.promise);
      if (lost) throw lost;
      if (this.#isClosed) throw new ReportableError("The message bus is closed");
    } catch (error) {
      client.close();
      throw error;
    }
    this.#client = client;
    this.#lastHeardAtMs = Date.now();
    this.#retryMs = FIRST_RETRY_MS;
    clearTimeout(this.#outage);
    clearTimeout(this.#retry);
    this.#outage = undefined;
    this.#receive();
  }

  async #checkNotified(notified: Promise<void>): Promise<void> {
    await this.#database.query("SELECT pg_notify($1, '')", [CHANNEL_PREFIX + this.#instance]);
    let timer: NodeJS.Timeout | undefined;
    const tooLate = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new ReportableError("No notifications arrive. DATABASE_URL_UNPOOLED has to be a direct connection to the same database as DATABASE_URL.")), LONGEST_NOTIFICATION_MS);
    });
    try {
      await Promise.race([notified, tooLate]);
    } finally {
      clearTimeout(timer);
    }
  }

  #lose(client: NotificationClient, error: unknown): void {
    if (this.#client !== client) return;
    this.#client = undefined;
    client.close();
    if (this.#isClosed) return;
    logFailure("notifications_lost", error);
    this.#outage ??= setTimeout(() => this.#interrupt(), LONGEST_OUTAGE_MS).unref();
    this.#reconnectIn(0);
  }

  #reconnectIn(delayMs: number): void {
    clearTimeout(this.#retry);
    this.#retry = setTimeout(async () => {
      try {
        await this.#connected();
      } catch (error) {
        if (this.#isClosed) return;
        logFailure("reconnect_failed", error);
        this.#reconnectIn(this.#retryMs);
        this.#retryMs = Math.min(this.#retryMs * 2, LONGEST_RETRY_MS);
      }
    }, delayMs).unref();
  }

  async #register(): Promise<void> {
    const wasKept = await this.#database.transaction(async (query) => {
      const kept = await query("UPDATE instances SET expires_at = now() + make_interval(secs => $2) WHERE id = $1 AND expires_at > now() RETURNING id", [this.#instance, INSTANCE_SECONDS]);
      if (kept.length) return true;
      await query("DELETE FROM instances WHERE id = $1", [this.#instance]);
      await query("INSERT INTO instances (id, expires_at) VALUES ($1, now() + make_interval(secs => $2))", [this.#instance, INSTANCE_SECONDS]);
      return false;
    });
    if (this.#isRegistered && !wasKept) this.#interrupt();
    this.#isRegistered = true;
  }

  #interrupt(): void {
    for (const listener of [...this.#interrupted]) listener();
  }

  async #beat(): Promise<void> {
    const client = this.#client;
    if (!client || this.#isBeating) return;
    this.#isBeating = true;
    try {
      await client.check();
      await this.#register();
      this.#lastHeardAtMs = Date.now();
    } catch (error) {
      this.#lose(client, error);
    }
    try {
      if (this.#client !== client) return;
      this.#receive();
      if (this.#unreleased.size) await this.#release([...this.#unreleased]);
      this.#heartbeats += 1;
      if (this.#heartbeats % HEARTBEATS_PER_CLEANUP === 0) await this.cleanUp();
    } catch (error) {
      logFailure("cleanup_failed", error);
    } finally {
      this.#isBeating = false;
    }
  }

  async #release(subscriptions: readonly string[]): Promise<void> {
    await this.#database.query("DELETE FROM listeners WHERE subscription = ANY($1::text[])", [subscriptions]);
    for (const id of subscriptions) this.#unreleased.delete(id);
  }

  #receive(): void {
    this.#hasMessages = true;
    if (!this.#isReceiving) void this.#receiveAll();
  }

  async #receiveAll(): Promise<void> {
    this.#isReceiving = true;
    clearTimeout(this.#receiveRetry);
    try {
      while (this.#hasMessages && !this.#isClosed) {
        this.#hasMessages = false;
        const messages = await this.#next();
        this.#receiveRetryMs = FIRST_RETRY_MS;
        this.#read = messages.map(({ id }) => id);
        if (messages.length) this.#hasMessages = true;
        for (const { topic, sealed, is_current: isCurrent } of messages) if (isCurrent) this.#dispatch(topic, sealed);
      }
    } catch (error) {
      logFailure("receive_failed", error);
      if (!this.#isClosed) this.#receiveRetry = setTimeout(() => this.#receive(), this.#receiveRetryMs).unref();
      this.#receiveRetryMs = Math.min(this.#receiveRetryMs * 2, LONGEST_RETRY_MS);
    } finally {
      this.#isReceiving = false;
    }
  }

  #next(): Promise<{ id: string; topic: string; sealed: Uint8Array; is_current: boolean }[]> {
    return this.#database.query(
      `WITH deleted AS (DELETE FROM messages WHERE id = ANY($2::bigint[]))
       SELECT id::text, topic, sealed, expires_at > now() AS is_current FROM messages
       WHERE instance = $1 AND id <> ALL($2::bigint[]) ORDER BY messages.id LIMIT ${MESSAGES_AT_ONCE}`,
      [this.#instance, this.#read],
    );
  }

  #dispatch(name: string, sealed: Uint8Array): void {
    const listening = [...this.#subscriptions.values()].filter(({ topics }) => topics.has(name));
    if (!listening.length) return;
    let message: string;
    try {
      message = this.#cipher.open(listening[0]!.topics.get(name)!, sealed);
    } catch (error) {
      logFailure("message_unreadable", error);
      return;
    }
    for (const { listener } of listening) listener(message);
  }
}
