import { randomUUID } from "node:crypto";
import { importJWK, type JWK, SignJWT } from "jose";
import type { Account } from "./accounts.ts";
import { ReportableError } from "./telemetry.ts";

export const SIGNING_ALGORITHM = "ML-DSA-65";
export const ACCESS_TOKEN_SECONDS = 60 * 60;
export const CLIENT_ID = "meh";

export type SignAccessToken = (account: Account, resource: string, nowMs: number) => Promise<string>;

export async function accessTokenSigner(issuer: string, signingKey: string): Promise<SignAccessToken> {
  const jwk = JSON.parse(signingKey) as JWK;
  if (jwk.alg !== SIGNING_ALGORITHM || !jwk.kid || !jwk.priv) throw new ReportableError(`SIGNING_KEY has to be a private ${SIGNING_ALGORITHM} key with a kid`);
  const key = await importJWK(jwk, SIGNING_ALGORITHM);
  const header = { alg: SIGNING_ALGORITHM, typ: "at+jwt", kid: jwk.kid };
  return (account, resource, nowMs) => {
    const issuedAt = Math.floor(nowMs / 1000);
    return new SignJWT({ client_id: CLIENT_ID, login: account.login, github_id: account.githubId })
      .setProtectedHeader(header)
      .setIssuer(issuer)
      .setAudience(resource)
      .setSubject(account.id)
      .setIssuedAt(issuedAt)
      .setExpirationTime(issuedAt + ACCESS_TOKEN_SECONDS)
      .setJti(randomUUID())
      .sign(key);
  };
}
