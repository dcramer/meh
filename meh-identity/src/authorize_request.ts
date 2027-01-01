import { CLIENT_ID } from "./access_token.ts";

export interface AuthorizeRequest {
  redirectUri: string;
  state: string;
  codeChallenge: string;
  resource: string;
  selectsAccount: boolean;
}

const LONGEST = 512;
const LOOPBACK = /^http:\/\/127\.0\.0\.1:([1-9]\d{0,4})\/auth\/callback$/;
const S256_CHALLENGE = /^[A-Za-z0-9_-]{43}$/;
const PUBLIC_HOST = /^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
const PRIVATE_SUFFIX = /\.(?:local|localhost|internal|lan|home|arpa|test|invalid|onion)$/;

export const isLoopbackRedirect = (uri: string): boolean => Number(LOOPBACK.exec(uri)?.[1] ?? Infinity) <= 65_535;

export function isPublicOrigin(text: string): boolean {
  const host = /^https:\/\/([^/]+)$/.exec(text)?.[1];
  return host !== undefined && host.length <= 253 && PUBLIC_HOST.test(host) && !PRIVATE_SUFFIX.test(host);
}

export function onlyValue(from: URLSearchParams, name: string): string | undefined {
  const [value, ...more] = from.getAll(name);
  return value && !more.length ? value : undefined;
}

export function parseAuthorizeRequest(from: URLSearchParams): AuthorizeRequest | undefined {
  const redirectUri = onlyValue(from, "redirect_uri");
  const state = onlyValue(from, "state");
  const codeChallenge = onlyValue(from, "code_challenge");
  const resource = onlyValue(from, "resource");
  const isFlow =
    onlyValue(from, "response_type") === "code" && onlyValue(from, "client_id") === CLIENT_ID && onlyValue(from, "code_challenge_method") === "S256";
  if (!isFlow || !redirectUri || !state || !codeChallenge || !resource) return undefined;
  if (!isLoopbackRedirect(redirectUri) || state.length > LONGEST || !S256_CHALLENGE.test(codeChallenge) || !isPublicOrigin(resource)) return undefined;
  return { redirectUri, state, codeChallenge, resource, selectsAccount: from.getAll("prompt").includes("select_account") };
}
