import { decodeProtectedHeader, errors, importJWK, jwtVerify } from "jose";
import type { IdentityIssuer } from "./identity_issuer.ts";

const SIGNING_ALGORITHM = "ML-DSA-65";
const TOKEN_TYPE = "at+jwt";
const CLIENT_ID = "meh";
const LONGEST_SECONDS = 60 * 60;
const CLOCK_SKEW_SECONDS = 60;

export interface Publisher {
  account: string;
  login: string;
  githubId: number;
}

export class UnknownSigningKeyError extends Error {}

export async function verifyAccessToken(token: string, audience: string, issuer: IdentityIssuer, nowMs: number): Promise<Publisher | undefined> {
  let keyId: string | undefined;
  try {
    const header = decodeProtectedHeader(token);
    if (header.alg !== SIGNING_ALGORITHM) return undefined;
    keyId = header.kid;
  } catch {
    return undefined;
  }
  const jwk = issuer.publicKeys.find((key) => key.kid === keyId);
  if (!jwk) throw new UnknownSigningKeyError(`No key ${keyId}`);
  try {
    const { payload } = await jwtVerify(token, await importJWK(jwk, SIGNING_ALGORITHM), {
      algorithms: [SIGNING_ALGORITHM],
      typ: TOKEN_TYPE,
      issuer: issuer.url,
      audience,
      clockTolerance: CLOCK_SKEW_SECONDS,
      maxTokenAge: LONGEST_SECONDS,
      requiredClaims: ["sub", "exp", "iat"],
      currentDate: new Date(nowMs),
    });
    const { aud, sub, exp, iat, client_id: clientId, login, github_id: githubId } = payload;
    const isOurs = aud === audience && clientId === CLIENT_ID && exp! - iat! <= LONGEST_SECONDS;
    if (!isOurs || !sub || typeof login !== "string" || !Number.isSafeInteger(githubId)) return undefined;
    return { account: sub, login, githubId: githubId as number };
  } catch (error) {
    if (error instanceof errors.JOSEError) return undefined;
    throw error;
  }
}
