export interface GitHubUser {
  id: number;
  login: string;
  createdAtMs: number;
}

export interface GitHubApp {
  clientId: string;
  clientSecret: string;
  callbackUrl: string;
}

const LONGEST_MS = 10_000;
const HEADERS = { Accept: "application/json", "User-Agent": "meh-identity" };

export class GitHubError extends Error {}

export function gitHubAuthorizeUrl(app: GitHubApp, state: string, codeChallenge: string, selectsAccount: boolean): string {
  const url = new URL("https://github.com/login/oauth/authorize");
  url.search = new URLSearchParams({
    client_id: app.clientId,
    redirect_uri: app.callbackUrl,
    state,
    code_challenge: codeChallenge,
    code_challenge_method: "S256",
    ...(selectsAccount ? { prompt: "select_account" } : {}),
  }).toString();
  return url.toString();
}

export async function readGitHubUser(app: GitHubApp, code: string, codeVerifier: string, fetcher: typeof fetch): Promise<GitHubUser> {
  const ask = async (url: string, init: RequestInit): Promise<Record<string, unknown>> => {
    try {
      const response = await fetcher(url, { ...init, redirect: "error", signal: AbortSignal.timeout(LONGEST_MS) });
      const answer: unknown = response.ok ? await response.json() : undefined;
      if (!answer || typeof answer !== "object") throw new GitHubError(`${new URL(url).hostname} answered ${response.status}`);
      return answer as Record<string, unknown>;
    } catch (error) {
      if (error instanceof GitHubError) throw error;
      throw new GitHubError(`couldn't reach ${new URL(url).hostname}`);
    }
  };
  const granted = await ask("https://github.com/login/oauth/access_token", {
    method: "POST",
    headers: HEADERS,
    body: new URLSearchParams({
      client_id: app.clientId,
      client_secret: app.clientSecret,
      redirect_uri: app.callbackUrl,
      code,
      code_verifier: codeVerifier,
    }),
  });
  if (typeof granted.access_token !== "string") throw new GitHubError("GitHub refused the code");
  const user = await ask("https://api.github.com/user", {
    headers: { ...HEADERS, Authorization: `Bearer ${granted.access_token}`, "X-GitHub-Api-Version": "2022-11-28" },
  });
  const createdAtMs = Date.parse(String(user.created_at));
  if (!Number.isSafeInteger(user.id) || typeof user.login !== "string" || !user.login || Number.isNaN(createdAtMs)) {
    throw new GitHubError("GitHub didn't say who signed in");
  }
  return { id: user.id as number, login: user.login, createdAtMs };
}
