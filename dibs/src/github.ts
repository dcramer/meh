const SITE = "https://github.com";
const API = "https://api.github.com";
const TIMEOUT_MS = 10_000;
const FEW_CALLS_LEFT = 500;
const CONNECTED_MS = 50 * 60_000;
const DESCRIBED_MS = 60_000;
const PAGE = 100;
const MOST_INSTALLATIONS = 12;
const MOST_PAGES = 3;
const INSIDERS = new Set(["OWNER", "MEMBER", "COLLABORATOR"]);

export class SignInExpired extends Error {}
export class NotInstalled extends Error {}
export class GitHubUnavailable extends Error {}

export interface Credentials {
  clientId: string;
  clientSecret: string;
  privateKey: string;
}

export interface User {
  id: number;
  login: string;
}

export interface Repository {
  id: number;
  name: string;
}

export interface Listing {
  repositories: Repository[];
  isComplete: boolean;
}

export interface Commit {
  sha: string;
  login: string | null;
  name: string;
  subject: string;
  at: number;
}

export interface PullRequest {
  number: number;
  author: User;
  title: string | null;
  branch: string | null;
  updatedAt: number;
}

export function authorizeUrl(clientId: string, callback: string, state: string, challenge: string): string {
  const url = new URL(`${SITE}/login/oauth/authorize`);
  url.search = new URLSearchParams({
    client_id: clientId,
    redirect_uri: callback,
    state,
    code_challenge: challenge,
    code_challenge_method: "S256",
    prompt: "select_account",
  }).toString();
  return url.toString();
}

export async function identify(credentials: Credentials, callback: string, code: string, verifier: string): Promise<{ user: User; listing: Listing }> {
  const response = await send(`${SITE}/login/oauth/access_token`, {
    method: "POST",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({
      client_id: credentials.clientId,
      client_secret: credentials.clientSecret,
      code,
      redirect_uri: callback,
      code_verifier: verifier,
    }),
  });
  const answer = (await response.json().catch(() => ({}))) as { access_token?: unknown; error?: unknown };
  if (answer.error === "bad_verification_code") throw new SignInExpired("GitHub's code expired or was already used");
  if (typeof answer.access_token !== "string" || !answer.access_token)
    throw new GitHubUnavailable(`GitHub refused the sign-in: ${String(answer.error ?? response.status)}`);
  try {
    const token = `Bearer ${answer.access_token}`;
    const [user, listing] = await Promise.all([call("/user", token).then(read).then(asUser), listPushable(token)]);
    return { user, listing };
  } finally {
    await deleteUserToken(credentials, answer.access_token);
  }
}

async function listPushable(token: string): Promise<Listing> {
  let isComplete = true;
  const failed = (error: unknown): null => {
    if (!(error instanceof GitHubUnavailable)) throw error;
    console.warn("repositories_not_listed", error.message);
    isComplete = false;
    return null;
  };
  const page = async (path: string, name: string, number: number): Promise<any[]> => {
    const found = (await call(`${path}?per_page=${PAGE}&page=${number}`, token).then(read).catch(failed)) as Record<string, any[]> | null;
    return found?.[name] ?? [];
  };
  const installations = (await page("/user/installations", "installations", 1)).filter((found) => !found.suspended_at);
  if (installations.length > MOST_INSTALLATIONS) isComplete = false;
  const lists = await Promise.all(
    installations.slice(0, MOST_INSTALLATIONS).map(async ({ id }) => {
      const all: any[] = [];
      for (let number = 1; number <= MOST_PAGES; number++) {
        const found = await page(`/user/installations/${Number(id)}/repositories`, "repositories", number);
        all.push(...found);
        if (found.length < PAGE) return all;
      }
      isComplete = false;
      return all;
    }),
  );
  return { repositories: lists.flat().filter((found) => found.permissions?.push === true).map(asRepository), isComplete };
}

export async function findRepository(credentials: Credentials, name: string): Promise<Repository | null> {
  const jwt = `Bearer ${await signJwt(credentials)}`;
  const installation = (await read(await call(`/repos/${name}/installation`, jwt))) as { id?: unknown; suspended_at?: unknown } | null;
  if (!installation) return null;
  const token = await openInstallation(jwt, installation, {});
  const found = token && (await read(await call(`/repos/${name}`, `Bearer ${token}`)));
  return found ? asRepository(found) : null;
}

async function openInstallation(jwt: string, installation: { id?: unknown; suspended_at?: unknown }, only: object): Promise<string | null> {
  if (installation.suspended_at) return null;
  const opened = await call(`/app/installations/${Number(installation.id)}/access_tokens`, jwt, {
    method: "POST",
    body: JSON.stringify({ ...only, permissions: { metadata: "read" } }),
  });
  if ([404, 422].includes(opened.status)) return null;
  const { token } = ((await read(opened)) ?? {}) as { token?: unknown };
  if (typeof token !== "string" || !token) throw new GitHubUnavailable("GitHub gave the app no access");
  return token;
}

async function deleteUserToken({ clientId, clientSecret }: Credentials, token: string): Promise<void> {
  const authorization = `Basic ${btoa(`${clientId}:${clientSecret}`)}`;
  const response = await call(`/applications/${encodeURIComponent(clientId)}/token`, authorization, {
    method: "DELETE",
    body: JSON.stringify({ access_token: token }),
  }).catch(() => undefined);
  if (!response?.ok) console.warn("github_user_token_kept", response?.status);
}

export class RepositoryApp {
  private described: Promise<Repository & { isPrivate: boolean }> | undefined;
  private describedUntil = 0;
  private connecting: Promise<string> | undefined;
  private connectedUntil = 0;

  constructor(
    private readonly credentials: Credentials,
    private readonly id: number,
  ) {}

  describe(): Promise<Repository & { isPrivate: boolean }> {
    if (this.described && Date.now() < this.describedUntil) return this.described;
    this.describedUntil = Date.now() + DESCRIBED_MS;
    const described = this.get(`/repositories/${this.id}`).then((found) => {
      if (!found) throw new NotInstalled(`There's no repository ${this.id}`);
      return { ...asRepository(found), isPrivate: (found as { private?: unknown }).private !== false };
    });
    this.described = described;
    described.catch(() => {
      if (this.described === described) this.described = undefined;
    });
    return described;
  }

  async findPusher(id: number): Promise<{ login: string; canPush: boolean; isAdmin: boolean } | null> {
    const found = await this.get(`/user/${id}`);
    if (!found) return null;
    const user = asUser(found);
    if (user.id !== id) throw new GitHubUnavailable("GitHub answered about another account");
    const access = (await this.get(`/repositories/${this.id}/collaborators/${encodeURIComponent(user.login)}/permission`)) as {
      permission?: unknown;
      user?: { id?: unknown };
    } | null;
    const isTheirs = access?.user?.id === id;
    const isAdmin = isTheirs && access.permission === "admin";
    return { login: user.login, canPush: isAdmin || (isTheirs && access.permission === "write"), isAdmin };
  }

  async findUser(login: string): Promise<User | null> {
    const found = await this.get(`/users/${encodeURIComponent(login)}`);
    if (!found || (found as { type?: unknown }).type !== "User") return null;
    return asUser(found);
  }

  async readCommits(): Promise<Commit[]> {
    const found = ((await this.get(`/repositories/${this.id}/commits?per_page=100`)) ?? []) as any[];
    return found.map((commit) => ({
      sha: String(commit.sha),
      login: typeof commit.author?.login === "string" ? commit.author.login : null,
      name: String(commit.commit?.author?.name ?? "someone"),
      subject: String(commit.commit?.message ?? "").split("\n")[0] ?? "",
      at: Date.parse(commit.commit?.committer?.date) || 0,
    }));
  }

  async readPullRequests(): Promise<PullRequest[]> {
    const path = `/repositories/${this.id}/pulls?state=open&sort=updated&direction=desc&per_page=50`;
    return (((await this.get(path)) ?? []) as any[]).map(asPullRequest);
  }

  async readPullRequest(number: number): Promise<PullRequest | null> {
    const found = await this.get(`/repositories/${this.id}/pulls/${number}`);
    return found ? asPullRequest(found) : null;
  }

  private async get(path: string): Promise<unknown> {
    const first = await call(path, `Bearer ${await this.connect()}`);
    if (first.status !== 401 && (first.status !== 403 || isRateLimited(first))) return read(first);
    this.connecting = undefined;
    return read(await call(path, `Bearer ${await this.connect()}`));
  }

  private connect(): Promise<string> {
    if (this.connecting && Date.now() < this.connectedUntil) return this.connecting;
    this.connectedUntil = Date.now() + CONNECTED_MS;
    const connecting = this.open().catch((error) => {
      if (this.connecting === connecting) this.connecting = undefined;
      throw error;
    });
    this.connecting = connecting;
    return connecting;
  }

  private async open(): Promise<string> {
    const jwt = `Bearer ${await signJwt(this.credentials)}`;
    const installation = (await read(await call(`/repositories/${this.id}/installation`, jwt))) as { id?: unknown; suspended_at?: unknown } | null;
    const token = installation && (await openInstallation(jwt, installation, { repository_ids: [this.id] }));
    if (!token) throw new NotInstalled("The app may not see the repository");
    return token;
  }
}

async function signJwt({ clientId, privateKey }: Credentials): Promise<string> {
  const der = Uint8Array.from(atob(privateKey.replace(/-----[A-Z ]+-----|\s/g, "")), (letter) => letter.charCodeAt(0));
  const key = await crypto.subtle.importKey("pkcs8", der, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
  const now = Math.floor(Date.now() / 1000);
  const part = (value: object) => base64url(new TextEncoder().encode(JSON.stringify(value)));
  const text = `${part({ alg: "RS256", typ: "JWT" })}.${part({ iat: now - 60, exp: now + 540, iss: clientId })}`;
  const signature = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, new TextEncoder().encode(text));
  return `${text}.${base64url(new Uint8Array(signature))}`;
}

export function base64url(bytes: Uint8Array): string {
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function asPullRequest(found: any): PullRequest {
  const isInsideBranch = found.head?.repo?.id !== undefined && found.head.repo.id === found.base?.repo?.id;
  const isInsider = INSIDERS.has(found.author_association) || found.user?.type === "Bot";
  const isFromInside = isInsideBranch && isInsider;
  return {
    number: Number(found.number),
    author: found.user ? asUser(found.user) : { id: 0, login: "ghost" },
    title: isFromInside ? String(found.title) : null,
    branch: isFromInside ? String(found.head.ref) : null,
    updatedAt: Date.parse(found.updated_at) || 0,
  };
}

function asUser(found: unknown): User {
  const { id, login } = (found ?? {}) as Partial<User>;
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id <= 0 || typeof login !== "string" || !login)
    throw new GitHubUnavailable("GitHub sent an account without an ID or name");
  return { id, login };
}

function asRepository(found: any): Repository {
  if (!Number.isSafeInteger(found?.id) || typeof found.full_name !== "string") throw new GitHubUnavailable("GitHub sent a repository without an ID or name");
  return { id: found.id, name: found.full_name };
}

async function call(path: string, authorization: string, init: RequestInit = {}): Promise<Response> {
  return send(API + path, {
    ...init,
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: authorization,
      "Content-Type": "application/json",
      "X-GitHub-Api-Version": "2022-11-28",
    },
  });
}

const isRateLimited = (response: Response) => response.headers.has("Retry-After") || response.headers.get("X-RateLimit-Remaining") === "0";

async function read(response: Response): Promise<unknown> {
  if (response.status === 404) return null;
  if (!response.ok) throw new GitHubUnavailable(`GitHub answered ${response.status}`);
  return await response.json().catch(() => {
    throw new GitHubUnavailable("GitHub's answer couldn't be read");
  });
}

async function send(url: string, init: RequestInit): Promise<Response> {
  try {
    const response = await fetch(url, {
      ...init,
      headers: { ...(init.headers as Record<string, string>), "User-Agent": "dibs" },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    const left = response.headers.get("X-RateLimit-Remaining");
    if (left !== null && Number(left) < FEW_CALLS_LEFT) console.warn("github_calls_left", left, response.headers.get("X-RateLimit-Resource"));
    return response;
  } catch {
    throw new GitHubUnavailable("GitHub couldn't be reached");
  }
}
