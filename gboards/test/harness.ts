import { Client, StreamableHTTPClientTransport, UnauthorizedError } from "@modelcontextprotocol/client";
import { convertV4MiniflareOptions, Log, LogLevel, Miniflare, Response as WorkerResponse } from "miniflare";
import { spawn } from "node:child_process";
import { once } from "node:events";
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
import { CLIENT_ID, CLIENT_SECRET, FakeGitHub, PRIVATE_KEY, REPOSITORY } from "./fake_github.ts";

export type Account = ReturnType<FakeGitHub["account"]>;
export const WEBHOOK_SECRET = "webhook-secret";
export const APP_CALLBACK = "http://127.0.0.1:3456/callback";

const HOST = process.env.GBOARDS_HOST ?? "cloudflare";
const MANY = 10_000;

interface Running {
  storageOf(kind: "Board" | "Account", id: number): Promise<(query: string, ...values: unknown[]) => Promise<any[]>>;
  keyValues(): Promise<string>;
  stop(): Promise<void>;
}

export async function startBoard(strangersLimit = MANY) {
  const github = new FakeGitHub();
  const port = await freePort();
  const url = `http://localhost:${port}`;
  const settings = { PUBLIC_URL: url, GITHUB_CLIENT_ID: CLIENT_ID, GITHUB_CLIENT_SECRET: CLIENT_SECRET, GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "gboards-test", GITHUB_WEBHOOK_SECRET: WEBHOOK_SECRET };
  const limits = { strangers: strangersLimit, viewers: 600, callers: MANY, registrations: MANY };
  const running = await (HOST === "node" ? startNode : startCloudflare)(github, port, settings, limits);
  const sqlOf = async (kind: "Board" | "Account", id: number, query: string, ...values: unknown[]) => (await running.storageOf(kind, id))(query, ...values);
  return {
    url,
    github,
    sqlOf,
    sql: (query: string, ...values: unknown[]) => sqlOf("Board", 42, query, ...values),
    recheckNow: () => sqlOf("Board", 42, "UPDATE people SET checked_at = 0"),
    keyValues: running.keyValues,
    stop: running.stop,
  };
}

async function startCloudflare(github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>): Promise<Running> {
  const runtime = new Miniflare(
    convertV4MiniflareOptions({
      name: "gboards",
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
      const storage = await runtime.unsafeGetDurableObjectStorage("gboards", kind, { name: String(id) });
      return (query, ...values) => storage.exec(query, ...(values as any[])) as Promise<any[]>;
    },
    async keyValues() {
      const kept = (await runtime.getKVNamespace("OAUTH_KV")) as any;
      const { keys } = await kept.list();
      return JSON.stringify(await Promise.all(keys.map(async ({ name }: { name: string }) => [name, await kept.get(name)])));
    },
    stop: () => runtime.dispose(),
  };
}

function createBoard(file: string, id: number) {
  const database = new Database(file);
  new Board({ id, sql: database } as unknown as Storage, {} as Env);
  database.close();
}

async function startNode(github: FakeGitHub, port: number, settings: Record<string, string>, limits: Record<string, number>): Promise<Running> {
  const fake = createHttpServer(async (request, response) => {
    const parts: Buffer[] = [];
    for await (const part of request) parts.push(part);
    const headers = new Headers(request.headers as Record<string, string>);
    const { body, status, location } = await github.answer({ url: headers.get("X-Asked-Url")!, method: request.method!, headers, text: async () => Buffer.concat(parts).toString() });
    response.writeHead(status, { "Content-Type": "application/json", ...(location ? { Location: location } : {}) }).end(body);
  }).listen(0, "127.0.0.1");
  await once(fake, "listening");
  const folder = mkdtempSync(join(tmpdir(), "gboards-"));
  const child = spawn(process.execPath, ["--no-warnings", "--experimental-transform-types", "--import", "./test/node_preload.mjs", "test/node_host.ts"], {
    env: { PATH: process.env.PATH, ...settings, PORT: String(port), DATA_FOLDER: folder, LIMITS: JSON.stringify(limits), FAKE_GITHUB: `http://127.0.0.1:${(fake.address() as AddressInfo).port}` },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const ended = once(child, "exit");
  await Promise.race([once(child.stdout, "data"), ended.then(([code]) => Promise.reject(new Error(`The Node host ended with ${code}`)))]);
  const open = async <T>(file: string, use: (database: DatabaseSync) => T): Promise<T> => {
    await nextTurn();
    const database = new DatabaseSync(join(folder, file), { timeout: 5_000 });
    try {
      return use(database);
    } finally {
      database.close();
    }
  };
  mkdirSync(join(folder, "boards"), { recursive: true });
  return {
    storageOf: async (kind, id) => async (query, ...values) => {
      if (kind === "Board" && !existsSync(join(folder, `boards/${id}.sqlite`))) createBoard(join(folder, `boards/${id}.sqlite`), id);
      return open(`${kind.toLowerCase()}s/${id}.sqlite`, (database) => database.prepare(query).all(...(values as any[])).map((row) => ({ ...row })));
    },
    keyValues: async () => open("gboards.sqlite", (database) => JSON.stringify(database.prepare("SELECT key, value, metadata FROM key_values").all())),
    async stop() {
      child.kill("SIGTERM");
      await ended;
      fake.closeAllConnections();
      fake.close();
      rmSync(folder, { recursive: true, force: true });
    },
  };
}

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
