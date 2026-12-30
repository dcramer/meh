import { createHash, generateKeyPairSync, randomBytes, verify } from "node:crypto";

export const CLIENT_ID = "board-client";
export const CLIENT_SECRET = "board-secret";
export const REPOSITORY = "acme/rocket";

const keys = generateKeyPairSync("rsa", { modulusLength: 2048 });
export const PRIVATE_KEY = keys.privateKey.export({ type: "pkcs8", format: "der" }).toString("base64");

type Account = { id: number; login: string; canPush: boolean; pushesOnlyTo?: string[]; type?: string; permission?: string };
type Repository = { id: number; name: string; isPrivate: boolean; isInstalled: boolean; oldName?: string };
type Asked = { url: string; method: string; headers: { get(name: string): string | null }; text(): Promise<string> };
type Answer = { body: string | null; status: number; location?: string };
type Code = { account: Account; challenge: string; redirectUri: string };

export class FakeGitHub {
  accounts: Account[] = [];
  tokens = new Map<string, Account>();
  codes = new Map<string, Code>();
  repositories: Repository[] = [{ id: 42, name: REPOSITORY, isPrivate: false, isInstalled: true }];
  isDown = false;
  isActivityDown = false;
  omitPermissions = false;
  appTokens = new Set<string>();
  requests: string[] = [];
  holdNextPermission: Promise<void> | undefined;
  authorizations: URL[] = [];
  commits: unknown[] = [];
  pulls: any[] = [];

  account(id: number, login: string, canPush: boolean): Account {
    const account = { id, login, canPush, type: "User" };
    this.accounts.push(account);
    return account;
  }

  approve(url: URL, account: Account): URL {
    this.authorizations.push(url);
    const redirectUri = url.searchParams.get("redirect_uri")!;
    const code = randomBytes(12).toString("hex");
    this.codes.set(code, { account, challenge: url.searchParams.get("code_challenge")!, redirectUri });
    const back = new URL(redirectUri);
    back.searchParams.set("code", code);
    back.searchParams.set("state", url.searchParams.get("state")!);
    return back;
  }

  uninstall() {
    this.repositories[0]!.isInstalled = false;
    this.appTokens.clear();
  }

  add(id: number, name: string, isPrivate = false): Repository {
    const repository = { id, name, isPrivate, isInstalled: true };
    this.repositories.push(repository);
    return repository;
  }

  canPush(account: Account, repository: Repository): boolean {
    return account.pushesOnlyTo ? account.pushesOnlyTo.includes(repository.name) : account.canPush;
  }

  async answer(request: Asked): Promise<Answer> {
    const url = new URL(request.url);
    const [, asked, rest = ""] = /^\/repos\/([^/]+\/[^/]+)(\/.*)?$/.exec(url.pathname) ?? [];
    const moved = asked && this.repositories.find((repository) => repository.oldName === asked);
    if (moved) return { body: null, status: 301, location: `https://api.github.com/repositories/${moved.id}${rest}${url.search}` };
    return this.answerHere(request, request.url);
  }

  private async answerHere(request: Asked, address: string): Promise<Answer> {
    const url = new URL(address);
    this.requests.push(`${request.method} ${url.host}${url.pathname}`);
    if (this.isDown) return json({ message: "down" }, 503);
    if (!request.headers.get("User-Agent")) return json({ message: "no user agent" }, 403);
    if (url.host === "github.com" && url.pathname === "/login/oauth/access_token") return this.exchange(JSON.parse(await request.text()));
    if (url.host !== "api.github.com") return json({ message: "unexpected" }, 500);
    const [kind, credential = ""] = (request.headers.get("Authorization") ?? "").split(" ");
    if (kind === "Basic") {
      if (Buffer.from(credential, "base64").toString() !== `${CLIENT_ID}:${CLIENT_SECRET}`) return json({}, 401);
      if (request.method !== "DELETE" || url.pathname !== `/applications/${CLIENT_ID}/token`) return json({}, 404);
      const { access_token } = JSON.parse(await request.text());
      return this.tokens.delete(access_token) ? { body: null, status: 204 } : json({}, 422);
    }
    const [, byName, numbered, rest = ""] = /^\/(?:repos\/([^/]+\/[^/]+)|repositories\/(\d+))(\/.*)?$/.exec(url.pathname) ?? [];
    const repository = this.repositories.find((found) => (byName ? found.name.toLowerCase() === byName.toLowerCase() : found.id === Number(numbered)));
    if (rest === "/installation" || url.pathname.startsWith("/app/")) {
      if (!isFromTheApp(credential)) return json({}, 401);
      if (rest === "/installation") return repository?.isInstalled ? json({ id: 77 }) : json({}, 404);
      const asked = JSON.parse(await request.text());
      if (url.pathname !== "/app/installations/77/access_tokens" || JSON.stringify(asked.permissions) !== '{"metadata":"read"}') return json({}, 422);
      const only = asked.repository_ids as number[] | undefined;
      if (only && !only.every((id) => this.repositories.some((found) => found.id === id && found.isInstalled))) return json({}, 422);
      const token = `ghs_${randomBytes(18).toString("hex")}`;
      this.appTokens.add(token);
      return json({ token }, 201);
    }
    const signedIn = this.tokens.get(credential);
    if (signedIn) {
      if (url.pathname === "/user") return json({ id: signedIn.id, login: signedIn.login });
      if (url.pathname === "/user/installations") return json({ installations: [{ id: 77 }] });
      if (url.pathname !== "/user/installations/77/repositories") return json({}, 403);
      const seen = this.repositories.filter((found) => found.isInstalled && (!found.isPrivate || this.canPush(signedIn, found)));
      return json({ repositories: seen.map((found) => ({ id: found.id, full_name: found.name, permissions: { push: this.canPush(signedIn, found) } })) });
    }
    if (!this.appTokens.has(credential)) return json({ message: "Bad credentials" }, 401);
    if ((byName || numbered) && !repository) return json({}, 404);
    if (repository && !rest) return json({ id: repository.id, full_name: repository.name, private: repository.isPrivate });
    const byId = /^\/user\/(\d+)$/.exec(url.pathname)?.[1];
    if (byId) {
      const found = this.accounts.find((account) => account.id === Number(byId));
      return found ? json(found) : json({}, 404);
    }
    const named = (login: string) => this.accounts.find((account) => account.login.toLowerCase() === decodeURIComponent(login).toLowerCase());
    if (url.pathname.startsWith("/users/")) {
      const found = named(url.pathname.slice("/users/".length));
      return found ? json(found) : json({}, 404);
    }
    const asked = /\/collaborators\/([^/]+)\/permission$/.exec(url.pathname)?.[1];
    if (asked) {
      const found = { ...named(asked) } as Account;
      const held = this.holdNextPermission;
      this.holdNextPermission = undefined;
      await held;
      if (!found.id) return json({}, 404);
      if (this.omitPermissions) return json({ user: { id: found.id } });
      return json({ permission: found.permission ?? (this.canPush(found, repository!) ? "write" : "read"), user: { id: found.id, login: found.login } });
    }
    return repository?.isPrivate ? json({}, 403) : this.readPublic(rest);
  }

  private readPublic(rest: string) {
    if (this.isActivityDown) return json({}, 503);
    if (rest === "/commits") return json(this.commits);
    if (rest === "/pulls") return json(this.pulls);
    const number = /^\/pulls\/(\d+)$/.exec(rest)?.[1];
    const pull = this.pulls.find((pull) => pull.number === Number(number));
    return pull ? json(pull) : json({}, 404);
  }

  private exchange(body: Record<string, string>) {
    const code = this.codes.get(body.code!);
    this.codes.delete(body.code!);
    if (body.client_id !== CLIENT_ID || body.client_secret !== CLIENT_SECRET) return json({ error: "incorrect_client_credentials" });
    if (!code || code.redirectUri !== body.redirect_uri) return json({ error: "bad_verification_code" });
    const challenge = createHash("sha256").update(body.code_verifier ?? "").digest("base64url");
    if (challenge !== code.challenge) return json({ error: "bad_verification_code" });
    const token = `gho_${randomBytes(18).toString("hex")}`;
    this.tokens.set(token, code.account);
    return json({ access_token: token, token_type: "bearer", scope: "" });
  }
}

function isFromTheApp(jwt: string): boolean {
  const [header = "", claims = "", signature = ""] = jwt.split(".");
  if (!verify("sha256", Buffer.from(`${header}.${claims}`), keys.publicKey, Buffer.from(signature, "base64url"))) return false;
  const { iss, iat, exp } = JSON.parse(Buffer.from(claims, "base64url").toString());
  const now = Date.now() / 1000;
  return iss === CLIENT_ID && iat <= now && exp > now && exp - now <= 600;
}

const json = (body: unknown, status = 200) => ({ body: JSON.stringify(body) as string | null, status });
