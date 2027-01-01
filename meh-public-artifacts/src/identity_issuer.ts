import type { JWK } from "jose";

export interface IdentityIssuer {
  url: string;
  publicKeys: readonly JWK[];
}

export const MEH_IDENTITY: IdentityIssuer = {
  url: "https://id.meh.tools",
  publicKeys: [],
};
