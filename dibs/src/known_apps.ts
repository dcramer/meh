import type { ClientInfo } from "@cloudflare/workers-oauth-provider";

const MEH: ClientInfo = {
  clientId: "meh",
  clientName: "meh",
  redirectUris: ["http://127.0.0.1/auth/callback"],
  tokenEndpointAuthMethod: "none",
  grantTypes: ["authorization_code", "refresh_token"],
  responseTypes: ["code"],
};

const KNOWN = new Map([MEH].map((app) => [`client:${app.clientId}`, app]));

export const isKnownApp = (clientId: string) => KNOWN.has(`client:${clientId}`);

export const withKnownApps = (kept: KVNamespace): KVNamespace =>
  new Proxy(kept, {
    get(target, name) {
      const value = Reflect.get(target, name);
      if (typeof value !== "function") return value;
      if (name !== "get") return value.bind(target);
      return async (key: string, ...rest: unknown[]) => (KNOWN.has(key) ? structuredClone(KNOWN.get(key)) : value.call(target, key, ...rest));
    },
  });
