import { Client, StreamableHTTPClientTransport, UnauthorizedError } from "@modelcontextprotocol/client";
import { convertV4MiniflareOptions, Log, LogLevel, Miniflare, Response as WorkerResponse } from "miniflare";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { expect, onTestFinished } from "vitest";
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { type AddressInfo, createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setImmediate as nextTurn } from "node:timers/promises";
import { Board } from "../src/board.ts";
import type { Env } from "../src/env.ts";
import type { Storage } from "../src/host.ts";
import { Database } from "../src/hosts/node/database.ts";
import { MemoryDatabase } from "../src/hosts/postgres/memory_database.ts";
import { CLIENT_ID, CLIENT_SECRET, FakeGitHub, PRIVATE_KEY, REPOSITORY } from "./fake_github.ts";

export type Account = ReturnType<FakeGitHub["account"]>;
export const WEBHOOK_SECRET = "webhook-secret";
export const APP_CALLBACK = "http://127.0.0.1:3456/callback";

const HOST = (process.env.DIBS_HOST ?? "cloudflare") as "cloudflare" | "node" | "postgres";
const MANY = 10_000;

interface Running {
  storageOf(kind: "Board" | "Account", id: number): Promise<(query: string, ...values: unknown[]) => Promise<any[]>>;
  keyValues(): Promise<string>;
  cleanUp(): Promise<unknown>;
  useOneServer?(isOne: boolean): void;
  stop(): Promise<void>;
}

export async function startBoard(strangersLimit = MANY, more: Record<string, string> = {}) {
  const github = new FakeGitHub();
  const port = await freePort();
  const url = `http://localhost:${port}`;
  const settings = { PUBLIC_URL: url, GITHUB_CLIENT_ID: CLIENT_ID, GITHUB_CLIENT_SECRET: CLIENT_SECRET, GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "dibs-test", GITHUB_WEBHOOK_SECRET: WEBHOOK_SECRET, ...more };
  const limits = { strangers: strangersLimit, viewers: 600, callers: MANY, registrations: MANY, networks: MANY };
  const running = await STARTS[HOST](github, port, settings, limits);
  const sqlOf = async (kind: "Board" | "Account", id: number, query: string, ...values: unknown[]) => (await running.storageOf(kind, id))(query, ...values);
  return {
    url,
    github,
    sqlOf,
    sql: (query: string, ...values: unknown[]) => sqlOf("Board", 42, query, ...values),
    recheckNow: () => sqlOf("Board", 42, "UPDATE people SET checked_at = 0"),
    keyValues: running.keyValues,
    cleanUp: running.cleanUp,
    useOneServer() {
      running.useOneServer?.(true);
      onTestFinished(() => running.useOneServer?.(false));
    },
    stop: running.stop,
  };
}

async function startCloudflare(github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>): Promise<Running> {
  const runtime = new Miniflare(
    convertV4MiniflareOptions({
      name: "dibs",
      unsafeInspectDurableObjects: true,
      host: "127.0.0.1",
      port,
      log: new Log(LogLevel.ERROR),
      modules: true,
      scriptPath: "dist/cloudflare.js",
      compatibilityDate: "2026-12-01",
      compatibilityFlags: ["nodejs_compat", "global_fetch_strictly_public"],
      bindings: settings,
      kvNamespaces: ["OAUTH_KV"],
      durableObjects: { BOARD: { className: "Board", useSQLite: true }, ACCOUNT: { className: "Account", useSQLite: true } },
      ratelimits: Object.fromEntries(Object.entries(limits).map(([name, limit], at) => [name.toUpperCase(), { namespace_id: String(at + 1), simple: { limit, period: 60 as const } }])),
      outboundService: async (request) => {
        const { body, status, location } = await github.answer(request as any);
        return new WorkerResponse(body, { status, headers: { "Content-Type": "application/json", ...(location ? { Location: location } : {}) } });
      },
    }),
  );
  await runtime.ready;
  return {
    async storageOf(kind, id) {
      const storage = await runtime.unsafeGetDurableObjectStorage("dibs", kind, { name: String(id) });
      return (query, ...values) => storage.exec(query, ...(values as any[])) as Promise<any[]>;
    },
    async keyValues() {
      const kept = (await runtime.getKVNamespace("OAUTH_KV")) as any;
      const { keys } = await kept.list();
      return JSON.stringify(await Promise.all(keys.map(async ({ name }: { name: string }) => [name, await kept.get(name)])));
    },
    cleanUp: async () => (await runtime.getWorker()).scheduled({ cron: "0 4 * * *" }),
    stop: () => runtime.dispose(),
  };
}

function createBoard(file: string, id: number) {
  const database = new Database(file);
  new Board({ id, sql: database } as unknown as Storage, {} as Env);
  database.close();
}

async function startChild(script: string, github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>, more: Record<string, string>) {
  const fake = createHttpServer(async (request, response) => {
    const parts: Buffer[] = [];
    for await (const part of request) parts.push(part);
    const headers = new Headers(request.headers as Record<string, string>);
    const { body, status, location } = await github.answer({ url: headers.get("X-Asked-Url")!, method: request.method!, headers, text: async () => Buffer.concat(parts).toString() });
    response.writeHead(status, { "Content-Type": "application/json", ...(location ? { Location: location } : {}) }).end(body);
  }).listen(0, "127.0.0.1");
  await once(fake, "listening");
  const child = spawn(process.execPath, ["--no-warnings", "--experimental-transform-types", "--import", "./test/node_preload.mjs", script], {
    env: { PATH: process.env.PATH, ...settings, ...more, PORT: String(port), LIMITS: JSON.stringify(limits), FAKE_GITHUB: `http://127.0.0.1:${(fake.address() as AddressInfo).port}` },
    stdio: ["ignore", "inherit", "inherit", "ipc"],
    serialization: "advanced",
  });
  const ended = once(child, "exit");
  await Promise.race([once(child, "message"), ended.then(([code]) => Promise.reject(new Error(`${script} ended with ${code}`)))]);
  return {
    child,
    async stop() {
      child.kill("SIGTERM");
      await ended;
      fake.closeAllConnections();
      fake.close();
    },
  };
}

async function startNode(github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>): Promise<Running> {
  const folder = mkdtempSync(join(tmpdir(), "dibs-"));
  mkdirSync(join(folder, "boards"));
  const start = () => startChild("test/node_host.ts", github, port, settings, limits, { DATA_FOLDER: folder });
  let running = await start();
  const open = async <T>(file: string, use: (database: DatabaseSync) => T): Promise<T> => {
    await nextTurn();
    const database = new DatabaseSync(join(folder, file), { timeout: 5_000 });
    try {
      return use(database);
    } finally {
      database.close();
    }
  };
  return {
    storageOf: async (kind, id) => async (query, ...values) => {
      if (kind === "Board" && !existsSync(join(folder, `boards/${id}.sqlite`))) createBoard(join(folder, `boards/${id}.sqlite`), id);
      return open(`${kind.toLowerCase()}s/${id}.sqlite`, (database) => database.prepare(query).all(...(values as any[])).map((row) => ({ ...row })));
    },
    keyValues: async () => open("dibs.sqlite", (database) => JSON.stringify(database.prepare("SELECT key, value, metadata FROM key_values").all())),
    async cleanUp() {
      await running.stop();
      running = await start();
    },
    async stop() {
      await running.stop();
      rmSync(folder, { recursive: true, force: true });
    },
  };
}

async function startPostgres(github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>): Promise<Running> {
  const { child, stop } = await startChild("test/postgres_host.ts", github, port, settings, limits, { EMPTY_POSTGRES: process.env.EMPTY_POSTGRES!, CRON_SECRET: "cron" });
  const answers = new Map<number, (rows: any[]) => void>();
  child.on("message", ({ id, rows }: { id: number; rows: any[] }) => answers.get(id)?.(rows));
  let asked = 0;
  const query = (text: string, values: unknown[] = []) =>
    new Promise<any[]>((resolve) => {
      answers.set(++asked, resolve);
      child.send({ id: asked, text, values });
    });
  return {
    storageOf: async (kind, id) => async (statement, ...values) => {
      for (;;) {
        const [saved] = await query("SELECT version, data FROM dibs_objects WHERE kind = $1 AND id = $2", [kind.toLowerCase(), id]);
        const database = new MemoryDatabase();
        database.load(saved?.data);
        if (kind === "Board") new Board({ id, sql: database } as unknown as Storage, {} as Env);
        database.markSaved();
        const rows = database.exec(statement, ...(values as any[])).toArray();
        if (!database.hasChanged) return rows;
        const written = await query(
          saved
            ? "UPDATE dibs_objects SET version = gen_random_uuid(), data = $3 WHERE kind = $1 AND id = $2 AND version = $4 RETURNING id"
            : "INSERT INTO dibs_objects (kind, id, version, data) VALUES ($1, $2, gen_random_uuid(), $3) ON CONFLICT DO NOTHING RETURNING id",
          [kind.toLowerCase(), id, database.save(), ...(saved ? [saved.version] : [])],
        );
        if (written.length) return rows;
      }
    },
    keyValues: async () => JSON.stringify(await query("SELECT key, value, metadata FROM dibs_key_values")),
    cleanUp: async () => expect((await fetch(`http://127.0.0.1:${port}/cleanup`, { headers: { Authorization: "Bearer cron" } })).status).toBe(204),
    useOneServer: (isOnOneServer) => void child.send({ isOnOneServer }),
    stop,
  };
}

const STARTS = { cloudflare: startCloudflare, node: startNode, postgres: startPostgres };

export type TestBoard = Awaited<ReturnType<typeof startBoard>>;

export class Browser {
  cookies = new Map<string, string>();

  constructor(
    private readonly board: TestBoard,
    private readonly account: Account,
  ) {}

  async request(url: string | URL, init: RequestInit = {}): Promise<Response> {
    const headers = new Headers(init.headers);
    if (this.cookies.size) headers.set("Cookie", [...this.cookies].map(([name, value]) => `${name}=${value}`).join("; "));
    const response = await fetch(url, { ...init, headers, redirect: "manual" });
    for (const cookie of response.headers.getSetCookie()) {
      const [pair = "", ...attributes] = cookie.split("; ");
      const at = pair.indexOf("=");
      if (attributes.includes("Max-Age=0")) this.cookies.delete(pair.slice(0, at));
      else this.cookies.set(pair.slice(0, at), pair.slice(at + 1));
    }
    return response;
  }

  post(path: string, fields: Record<string, string>, origin = this.board.url) {
    return this.request(this.board.url + path, { method: "POST", body: new URLSearchParams(fields), headers: { Origin: origin } });
  }

  async consent(url: URL, decision = "approve"): Promise<Response> {
    const page = await (await this.request(url)).text();
    const handle = /name="handle" value="([^"]+)"/.exec(page)?.[1];
    if (!handle) throw new Error(`No consent page: ${page}`);
    return this.post("/authorize", { handle, decision });
  }

  approveAtGitHub(response: Response): URL {
    return this.board.github.approve(new URL(response.headers.get("Location")!), this.account);
  }

  async signIn(url: URL): Promise<Response> {
    return this.request(this.approveAtGitHub(await this.consent(url)));
  }

  async join(repository = REPOSITORY): Promise<string> {
    await this.request(this.approveAtGitHub(await this.request(`${this.board.url}/sign-in`)));
    const page = await (await this.request(`${this.board.url}/${repository}`)).text();
    await this.post(`/${repository}/join`, {});
    return page;
  }

  async openGuests(): Promise<Response> {
    const back = this.approveAtGitHub(await this.request(`${this.board.url}/${REPOSITORY}/guests`));
    const response = await this.request(back);
    return response.status === 303 ? this.request(`${this.board.url}/${REPOSITORY}/guests`) : response;
  }
}

export class App {
  information: any;
  saved: any;
  verifier = "";
  asked: URL | undefined;
  readonly redirectUrl = APP_CALLBACK;
  readonly clientMetadata = {
    client_name: "Test app",
    redirect_uris: [APP_CALLBACK],
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
    token_endpoint_auth_method: "none",
  };
  clientInformation = () => this.information;
  saveClientInformation = (information: unknown) => void (this.information = information);
  tokens = () => this.saved;
  saveTokens = (tokens: unknown) => void (this.saved = tokens);
  redirectToAuthorization = (url: URL) => void (this.asked = url);
  saveCodeVerifier = (verifier: string) => void (this.verifier = verifier);
  codeVerifier = () => this.verifier;

  constructor(private readonly board: TestBoard) {}

  transport() {
    return new StreamableHTTPClientTransport(new URL(`${this.board.url}/mcp`), { authProvider: this as any });
  }

  async startSignIn(): Promise<URL> {
    const client = new Client({ name: "test", version: "1" });
    await client.connect(this.transport()).catch((error) => {
      if (!(error instanceof UnauthorizedError)) throw error;
    });
    if (!this.asked) throw new Error("The board didn't ask to sign in");
    return this.asked;
  }

  async finishSignIn(response: Response) {
    const back = new URL(response.headers.get("Location")!);
    await this.transport().finishAuth(back.searchParams);
  }

  async connect(): Promise<Client> {
    const client = new Client({ name: "test", version: "1" });
    await client.connect(this.transport());
    return client;
  }
}

export async function signedIn(board: TestBoard, account: Account) {
  const app = new App(board);
  const browser = new Browser(board, account);
  await app.finishSignIn(await browser.signIn(await app.startSignIn()));
  const client = await app.connect();
  const call = async (name: string, args: Record<string, unknown> = {}) => {
    const result = (await client.callTool({ name, arguments: { repository: REPOSITORY, ...args } }, { timeout: 60_000 } as any)) as any;
    return { text: result.content[0].text as string, isError: result.isError === true };
  };
  return { app, browser, client, call };
}

export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address() as { port: number };
      server.close(() => resolve(port));
    });
  });
}
