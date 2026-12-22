import crypto from "node:crypto";
import { canonicalPushMessage } from "../src/push/verify.js";

const relayUrl = (process.env.RELAY_URL || "https://meh.tools/api/push").replace(/\/$/, "");
const token = process.env.DEVICE_TOKEN;
const sandbox = process.env.APNS_SANDBOX !== "false";

if (!token) {
  console.error("usage: DEVICE_TOKEN=<64-hex> [RELAY_URL=https://meh.tools/api/push] node scripts/push-test.mjs");
  process.exit(1);
}

const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
const spki = publicKey.export({ format: "der", type: "spki" });
const gateway = spki.subarray(spki.length - 32).toString("base64url");

const passRes = await fetch(`${relayUrl}/v1/pass`, {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ token, gateway, sandbox }),
});
const passJson = await passRes.json();
if (!passRes.ok) {
  console.error("pass failed:", passRes.status, passJson);
  process.exit(1);
}

const sent = Math.floor(Date.now() / 1000);
const sealed = Buffer.from(JSON.stringify({ probe: true, sent })).toString("base64url");
const fields = { sent, token, thread: "probe", until: sent + 300, silent: false, sealed };
const signature = crypto.sign(null, Buffer.from(canonicalPushMessage(fields), "utf8"), privateKey).toString("base64url");

const pushRes = await fetch(`${relayUrl}/v1/push`, {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ ...fields, pass: passJson.pass, signature }),
});
console.log(pushRes.status, await pushRes.json());
if (!pushRes.ok) {
  process.exit(1);
}
