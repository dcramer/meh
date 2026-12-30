import { Client, StreamableHTTPClientTransport, UnauthorizedError } from "@modelcontextprotocol/client";
import { convertV4MiniflareOptions, Log, LogLevel, Miniflare, Response as WorkerResponse } from "miniflare";
import { createServer } from "node:net";
import { CLIENT_ID, CLIENT_SECRET, FakeGitHub, PRIVATE_KEY, REPOSITORY } from "./fake_github.ts";

export type Account = ReturnType<FakeGitHub["account"]>;
export const WEBHOOK_SECRET = "webhook-secret";
export const APP_CALLBACK = "http://127.0.0.1:3456/callback";

export async function startBoard(strangersLimit = 10_000) {
  const github = new FakeGitHub();
  const port = await freePort();
  const url = `http://localhost:${port}`;
  const runtime = new Miniflare(
    convertV4MiniflareOptions({
      name: "gboards",
      unsafeInspectDurableObjects: true,
      host: "127.0.0.1",
      port,
      log: new Log(LogLevel.ERROR),
      modules: true,
      scriptPath: "dist/index.js",
      compatibilityDate: "2026-12-01",
      compatibilityFlags: ["nodejs_compat", "global_fetch_strictly_public"],
      bindings: { PUBLIC_URL: url, GITHUB_CLIENT_ID: CLIENT_ID, GITHUB_CLIENT_SECRET: CLIENT_SECRET, GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "gboards-test", GITHUB_WEBHOOK_SECRET: WEBHOOK_SECRET },
      kvNamespaces: ["OAUTH_KV"],
      durableObjects: { BOARD: { className: "Board", useSQLite: true }, ACCOUNT: { className: "Account", useSQLite: true } },
      ratelimits: { STRANGERS: { namespace_id: "1", simple: { limit: strangersLimit, period: 60 } }, VIEWERS: { namespace_id: "2", simple: { limit: 600, period: 60 } }, CALLERS: { namespace_id: "3", simple: { limit: 10_000, period: 60 } }, REGISTRATIONS: { namespace_id: "4", simple: { limit: 10_000, period: 60 } } },
      outboundService: async (request) => {
        const { body, status, location } = await github.answer(request as any);
        return new WorkerResponse(body, { status, headers: { "Content-Type": "application/json", ...(location ? { Location: location } : {}) } });
      },
    }),
  );
  await runtime.ready;
  const storageOf = (kind: string, id: number) => runtime.unsafeGetDurableObjectStorage("gboards", kind, { name: String(id) });
  const storage = await storageOf("Board", 42);
  return {
    url,
    github,
    runtime,
    sql: (query: string, ...values: unknown[]) => storage.exec(query, ...(values as any[])) as Promise<any[]>,
    sqlOf: async (kind: "Board" | "Account", id: number, query: string, ...values: unknown[]) => (await storageOf(kind, id)).exec(query, ...(values as any[])) as Promise<any[]>,
    recheckNow: () => storage.exec("UPDATE people SET checked_at = 0"),
    stop: () => runtime.dispose(),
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
