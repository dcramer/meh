import { ApnsClient } from "./apns.js";
import { createRelay } from "./handler.js";

let instance = null;

export function fromEnv(env = process.env) {
  const apns = new ApnsClient({
    keyId: env.APNS_KEY_ID,
    teamId: env.APNS_TEAM_ID,
    privateKey: env.APNS_KEY,
    topic: env.APNS_TOPIC || "tools.meh.phone",
    prodOrigin: env.APNS_ORIGIN || undefined,
    sandboxOrigin: env.APNS_SANDBOX_ORIGIN || undefined,
  });
  const relay = createRelay({
    passSecret: env.PASS_SECRET,
    apns,
    allowSandbox: env.APNS_ALLOW_SANDBOX !== "false",
  });
  return { relay, apns };
}

export function sharedRelay() {
  if (!instance) {
    instance = fromEnv();
  }
  return instance.relay;
}
