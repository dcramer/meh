import pg from "pg";

const LONGEST_MS = 5_000;

export interface NotificationHandlers {
  onNotification(): void;
  onLost(error?: Error): void;
}

export interface NotificationClient {
  check(): Promise<void>;
  close(): void;
}

export type Listen = (channel: string, handlers: NotificationHandlers) => Promise<NotificationClient>;

export function postgresNotifications(url: string): Listen {
  return async (channel, { onNotification, onLost }) => {
    const client = new pg.Client({ connectionString: url, keepAlive: true, connectionTimeoutMillis: LONGEST_MS, query_timeout: LONGEST_MS });
    const close = (): void => void client.end().catch(() => {});
    client.on("error", onLost);
    client.on("end", () => onLost());
    client.on("notification", onNotification);
    try {
      await client.connect();
      await client.query(`LISTEN ${channel}`);
    } catch (error) {
      close();
      throw error;
    }
    return { check: async () => void (await client.query("SELECT 1")), close };
  };
}
