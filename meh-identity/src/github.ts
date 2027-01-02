import { ReportableError, traceCall } from "./telemetry.ts";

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

const EXPECTED_REFUSALS = ["bad_verification_code", "unverified_user_email"];
const OUR_REFUSALS = ["incorrect_client_credentials", "redirect_uri_mismatch"];

export class GitHubError extends ReportableError {}
export class ExpectedRefusalError extends GitHubError {
  readonly refusal: string;

  constructor(refusal: string) {
    super(`GitHub refused the code: ${refusal}`);
    this.refusal = refusal;
  }
}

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
      const method = init.method ?? "GET";
      const response = await traceCall(`${method} ${url}`, "http.client", { "http.request.method": method }, () =>
        fetcher(url, { ...init, redirect: "error", signal: AbortSignal.timeout(LONGEST_MS) }),
      );
      const answer: unknown = response.ok ? await response.json() : undefined;
      if (!answer || typeof answer !== "object") throw new GitHubError(`${new URL(url).hostname} answered ${response.status}`);
      return answer as Record<string, unknown>;
    } catch (error) {
      if (error instanceof GitHubError) throw error;
      throw new GitHubError(`couldn't reach ${new URL(url).hostname}`, { cause: error });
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
  if (typeof granted.access_token !== "string") {
    const expected = EXPECTED_REFUSALS.find((known) => known === granted.error);
    if (expected) throw new ExpectedRefusalError(expected);
    throw new GitHubError(`GitHub refused the code: ${OUR_REFUSALS.find((known) => known === granted.error) ?? "unknown"}`);
  }
  const user = await ask("https://api.github.com/user", {
    headers: { ...HEADERS, Authorization: `Bearer ${granted.access_token}`, "X-GitHub-Api-Version": "2022-11-28" },
  });
  const createdAtMs = Date.parse(String(user.created_at));
  if (!Number.isSafeInteger(user.id) || typeof user.login !== "string" || !user.login || Number.isNaN(createdAtMs)) {
    throw new GitHubError("GitHub didn't say who signed in");
  }
  return { id: user.id as number, login: user.login, createdAtMs };
}
