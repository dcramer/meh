export type SqlValue = string | number | null;
export type Row = Record<string, SqlValue>;

export interface Rows<Of> {
  toArray(): Of[];
  one(): Of;
}

export interface Sql {
  exec<Of extends Row = Row>(query: string, ...values: SqlValue[]): Rows<Of>;
}

export interface Storage {
  readonly id: number;
  readonly sql: Sql;
  transaction<T>(act: () => T): T;
  alarm(): Promise<number | null>;
  setAlarm(at: number): Promise<void>;
  clear(): Promise<void>;
}

export type Remote<T> = {
  [Name in keyof T as T[Name] extends (...values: any[]) => unknown ? Name : never]: T[Name] extends (...values: infer Values) => infer Answer
    ? (...values: Values) => Promise<Awaited<Answer>>
    : never;
};

export const CALLS_A_MINUTE = { strangers: 60, viewers: 600, callers: 120, registrations: 10, networks: 600 };
export type Limit = keyof typeof CALLS_A_MINUTE;

export interface Core {
  alarm(): Promise<void>;
  reload(): void;
}
