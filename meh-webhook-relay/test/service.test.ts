import { connect as connectTo, type AddressInfo } from "node:net";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { exportJWK, generateKeyPair, type JWTPayload, SignJWT } from "jose";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryMessageBus } from "../src/buses/memory.ts";
import { type Config, configFromEnv, DEFAULT_MAX_BODY_BYTES } from "../src/config.ts";
import { CHECK_INTERVAL_MS, CONNECTION_MS, MOST_CONNECTIONS, PING_INTERVAL_MS, RECONNECT_EARLY_MS } from "../src/connections.ts";
import { addressOf, randomId } from "../src/crypto.ts";
import { ANSWER_WITHIN_MS } from "../src/deliveries.ts";
import { LARGEST_HEADERS } from "../src/headers.ts";
import { nodeServer } from "../src/node_server.ts";
import { LONGEST_BODY_MS, MOST_CONNECTS_A_MINUTE, MOST_WEBHOOKS_A_MINUTE, WebhookRelayService } from "../src/service.ts";
import { type Delivery, LARGEST_ANSWER_BODY, MOST_ADDRESSES, type StreamEvent } from "../src/wire.ts";

const WIRE = JSON.parse(readFileSync(join(import.meta.dirname, "../wire.json"), "utf8"));
const ORIGIN: string = WIRE.origin;
const ISSUER = "https://id.example.com";
const CRON = "cron-secret-0123456789abcdef0123456789";
const ADMIN = "admin-secret-0123456789abcdef0123456789";
const KEY: string = WIRE.connect.keys[0];
const HOOK: string = WIRE.ready.urls[0];
const { privateKey, publicKey } = await generateKeyPair("ML-DSA-65", { extractable: true });
const stranger = await generateKeyPair("ML-DSA-65", { extractable: true });
const jwk = { ...(await exportJWK(publicKey)), alg: "ML-DSA-65", kid: "one" };
const CONFIG: Config = {
  publicUrl: ORIGIN,
  allowedGitHubIds: "everyone",
  identity: { url: ISSUER, publicKeys: [jwk] },
  adminSecret: ADMIN,
  cronSecret: CRON,
  maxBodyBytes: DEFAULT_MAX_BODY_BYTES,
};

let bus: MemoryMessageBus;
let service: WebhookRelayService;
let logged: string;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  bus = new MemoryMessageBus();
  service = new WebhookRelayService(CONFIG, bus);
  logged = "";
  vi.spyOn(console, "error").mockImplementation((...words) => void (logged += words.join(" ")));
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

interface TokenChanges {
  claims?: JWTPayload;
  header?: Record<string, unknown>;
  key?: CryptoKey;
}

function tokenOf(name: string, { claims, header, key = privateKey }: TokenChanges = {}): Promise<string> {
  const at = Math.floor(Date.now() / 1000);
  return new SignJWT({ iss: ISSUER, aud: ORIGIN, sub: `account-${name}`, client_id: "meh", login: name, github_id: name.length, iat: at, exp: at + 3600, ...claims })
    .setProtectedHeader({ alg: "ML-DSA-65", typ: "at+jwt", kid: "one", ...header })
    .sign(key);
}

async function call(path: string, { token, ...init }: RequestInit & { token?: string } = {}): Promise<Response> {
  const headers = new Headers(init.headers);
  if (token) headers.set("Authorization", `Bearer ${token}`);
  return service.handle(new Request(new URL(path, ORIGIN), { method: "POST", ...init, headers }));
}

const seen = async (response: Response) => ({ status: response.status, retryAfter: response.headers.get("Retry-After"), json: await response.json() });
const refusal = (code: string) => {
  const { status, retry_after: retries } = WIRE.refusals[code];
  return { status, retryAfter: retries ? expect.stringMatching(/^[1-9]\d*$/) : null, json: { code, error: expect.any(String) } };
};

class Gateway {
  readonly #reader: ReadableStreamDefaultReader<Uint8Array>;
  readonly #token: string;
  #text = "";

  constructor(response: Response, token: string) {
    this.#reader = response.body!.getReader();
    this.#token = token;
  }

  async next(): Promise<StreamEvent | undefined> {
    while (!this.#text.includes("\n")) {
      const { done, value } = await this.#reader.read();
      if (done) return undefined;
      this.#text += Buffer.from(value).toString("utf8");
    }
    const end = this.#text.indexOf("\n") + 1;
    const line = this.#text.slice(0, end);
    this.#text = this.#text.slice(end);
    return JSON.parse(line) as StreamEvent;
  }

  async delivery(): Promise<Delivery> {
    const event = await this.next();
    expect(event).toMatchObject({ type: "delivery" });
    return event as StreamEvent & Delivery;
  }

  answer(id: string, answer: unknown = WIRE.answer): Promise<Response> {
    return call(`/v1/answers/${id}`, { token: this.#token, body: JSON.stringify(answer) });
  }

  leave(): Promise<void> {
    return this.#reader.cancel();
  }
}

const connectAs = async (name: string, keys = [KEY], changes?: TokenChanges): Promise<Response> => call("/v1/connect", { token: await tokenOf(name, changes), body: JSON.stringify({ keys }) });

async function connected(name = "dana", keys = [KEY], changes?: TokenChanges): Promise<Gateway> {
  const response = await connectAs(name, keys, changes);
  expect(response.status).toBe(200);
  const gateway = new Gateway(response, await tokenOf(name));
  expect(await gateway.next()).toMatchObject({ type: "ready" });
  return gateway;
}

const moderate = (action: string, who: unknown, token = ADMIN) => call(`/admin/${action}`, { token, body: JSON.stringify(who) });

describe("the shared wire format", () => {
  it("is what a gateway and a sender get", async () => {
    const response = await call("/v1/connect", { token: await tokenOf("dana"), body: JSON.stringify(WIRE.connect) });
    expect(response.headers.get("Content-Type")).toBe("application/x-ndjson");
    const gateway = new Gateway(response, await tokenOf("dana"));
    expect(await gateway.next()).toEqual(WIRE.ready);
    const { url, ...webhook } = WIRE.webhook;
    const sent = call(url, webhook);
    const delivery = await gateway.delivery();
    expect(delivery).toEqual({ ...WIRE.delivery, id: expect.stringMatching(/^[\w-]{43}$/) });
    expect((await gateway.answer(delivery.id)).status).toBe(200);
    const answered = await sent;
    expect({ status: answered.status, content_type: answered.headers.get("Content-Type"), body: await answered.text() }).toEqual(WIRE.answered);
    await vi.advanceTimersByTimeAsync(PING_INTERVAL_MS);
    expect(await gateway.next()).toEqual(WIRE.ping);
  });
});

describe("who may connect", () => {
  it.each<[string, () => TokenChanges]>([
    ["for another service", () => ({ claims: { aud: "https://other.example.com" } })],
    ["for several services", () => ({ claims: { aud: [ORIGIN, "https://other.example.com"] } })],
    ["from another issuer", () => ({ claims: { iss: "https://evil.example.com" } })],
    ["of another client", () => ({ claims: { client_id: "other" } })],
    ["that ended", () => ({ claims: { iat: Math.floor(Date.now() / 1000) - 7200, exp: Math.floor(Date.now() / 1000) - 3600 } })],
    ["that lasts too long", () => ({ claims: { exp: Math.floor(Date.now() / 1000) + 7200 } })],
    ["of another type", () => ({ header: { typ: "JWT" } })],
    ["signed by another key", () => ({ key: stranger.privateKey })],
  ])("refuses a token %s", async (_, changes) => {
    expect(await seen(await connectAs("dana", [KEY], changes()))).toEqual(refusal("signed_out"));
  });

  it("refuses everyone without a token, and says when it lacks the signing key", async () => {
    for (const path of ["/v1/connect", `/v1/answers/${randomId()}`]) expect(await seen(await call(path, { body: "{}" }))).toEqual(refusal("signed_out"));
    expect(await seen(await connectAs("dana", [KEY], { header: { kid: "two" } }))).toEqual(refusal("unknown_signing_key"));
  });

  it("says who is signed in, and only lets in who is listed", async () => {
    service = new WebhookRelayService({ ...CONFIG, allowedGitHubIds: new Set([4]) }, bus);
    expect(await (await call("/api/me", { method: "GET", token: await tokenOf("robin") })).json()).toEqual({ login: "robin" });
    expect((await connectAs("dana")).status).toBe(200);
    expect(await seen(await connectAs("robin"))).toEqual(refusal("not_allowed"));
  });

  it("refuses keys it can't use", async () => {
    const many = Array.from({ length: MOST_ADDRESSES + 1 }, randomId);
    const unusual = `${KEY.slice(0, -1)}d`;
    for (const keys of [undefined, [], [KEY, KEY], ["short"], [`${KEY}=`], [unusual], [7], many]) {
      expect((await call("/v1/connect", { token: await tokenOf(randomId()), body: JSON.stringify({ keys }) })).status, JSON.stringify(keys)?.slice(0, 80)).toBe(400);
    }
    const ready = (await new Gateway(await connectAs("dana", many.slice(1)), "").next()) as { urls: string[] };
    expect(ready.urls).toEqual(many.slice(1).map((key) => `${ORIGIN}/v1/hooks/${addressOf(key)}`));
  });

  it("limits connects a minute for each account", async () => {
    for (let count = 0; count < MOST_CONNECTS_A_MINUTE; count += 1) await (await connected()).leave();
    expect(await seen(await connectAs("dana"))).toEqual(refusal("too_many_requests"));
    await connected("robin");
  });

  it("has to sign in again when its token is about to end, or has", async () => {
    for (const left of [20, -30]) {
      const at = Math.floor(Date.now() / 1000);
      expect(await seen(await connectAs("dana", [KEY], { claims: { iat: at - 600, exp: at + left } }))).toEqual(refusal("signed_out"));
    }
  });
});

describe("a webhook", () => {
  it("gets an answer only from a gateway that's connected", async () => {
    expect(await seen(await call(HOOK, { body: "x" }))).toEqual(refusal("disconnected"));
    const gateway = await connected();
    await gateway.leave();
    expect(await seen(await call(HOOK, { body: "x" }))).toEqual(refusal("disconnected"));
    for (const path of ["/v1/hooks/short", "/v1/hooks", `${HOOK}/more`, "/v1", "/"]) expect((await call(path, { body: "x" })).status, path).toBe(404);
  });

  it("passes on any method and any bytes", async () => {
    const gateway = await connected();
    const body = Buffer.from([0, 255, 10, 13, 128]);
    for (const method of ["PUT", "PATCH", "DELETE", "OPTIONS"]) {
      const sent = call(HOOK, { method, body });
      const delivery = await gateway.delivery();
      expect(delivery).toMatchObject({ method, query: "", body: body.toString("base64") });
      await gateway.answer(delivery.id, { status: 204 });
      expect((await sent).status).toBe(204);
    }
    for (const method of ["GET", "HEAD"]) {
      const sent = call(`${HOOK}?challenge=1`, { method });
      const delivery = await gateway.delivery();
      expect(delivery).toMatchObject({ method, query: "challenge=1", body: "" });
      await gateway.answer(delivery.id, { status: 200, body: btoa("1") });
      expect(await (await sent).text()).toBe(method === "GET" ? "1" : "");
    }
  });

  it("keeps the headers that services sign with", async () => {
    const gateway = await connected();
    const sent = call(HOOK, { body: "x", headers: { "cf-webhook-auth": "a", "x-vercel-signature": "b", "x-vercel-oidc-token": "c", "cf-ray": "d" } });
    const { id, headers } = await gateway.delivery();
    expect(headers.filter(([name]) => /^(cf|x-vercel)-/.test(name))).toEqual([["cf-webhook-auth", "a"], ["x-vercel-signature", "b"]]);
    await gateway.answer(id);
    await sent;
  });

  it("is sent again later when nobody answers in time", async () => {
    const gateway = await connected();
    const sent = call(HOOK, { body: "x" });
    const { id } = await gateway.delivery();
    await vi.advanceTimersByTimeAsync(ANSWER_WITHIN_MS);
    expect(await seen(await sent)).toEqual(refusal("unanswered"));
    expect(await seen(await gateway.answer(id))).toEqual(refusal("not_waiting"));
  });

  it("isn't passed on after its sender got an answer", async () => {
    await connected();
    const subscribe = bus.subscribe.bind(bus);
    vi.spyOn(bus, "subscribe").mockImplementation(async (...its) => {
      await new Promise((done) => setTimeout(done, ANSWER_WITHIN_MS + 1000));
      return subscribe(...its);
    });
    const publish = vi.spyOn(bus, "publish");
    const sent = call(HOOK, { body: "x" });
    await vi.advanceTimersByTimeAsync(ANSWER_WITHIN_MS);
    expect(await seen(await sent)).toEqual(refusal("unanswered"));
    await vi.advanceTimersByTimeAsync(2000);
    expect(publish).not.toHaveBeenCalled();
  });

  it("expires when its sender stops waiting", async () => {
    await connected();
    const subscribe = bus.subscribe.bind(bus);
    vi.spyOn(bus, "subscribe").mockImplementation(async (...its) => {
      await new Promise((done) => setTimeout(done, 1500));
      return subscribe(...its);
    });
    const publish = vi.spyOn(bus, "publish");
    const sent = call(HOOK, { body: "x" });
    await vi.advanceTimersByTimeAsync(ANSWER_WITHIN_MS);
    expect(await seen(await sent)).toEqual(refusal("unanswered"));
    expect(publish.mock.calls.map((its: unknown[]) => its[2])).toEqual([(ANSWER_WITHIN_MS - 1500) / 1000]);
  });

  it("is refused when it's too large", async () => {
    const gateway = await connected();
    const fits = call(HOOK, { body: new Uint8Array(DEFAULT_MAX_BODY_BYTES) });
    const delivery = await gateway.delivery();
    expect(Buffer.from(delivery.body, "base64").length).toBe(DEFAULT_MAX_BODY_BYTES);
    await gateway.answer(delivery.id);
    expect((await fits).status).toBe(200);
    expect(await seen(await call(HOOK, { body: new Uint8Array(DEFAULT_MAX_BODY_BYTES + 1) }))).toEqual(refusal("too_large"));
    expect(await seen(await call(HOOK, { body: "x", headers: { "X-Long": "x".repeat(LARGEST_HEADERS) } }))).toEqual(refusal("headers_too_large"));
  });

  it("can't hold a request open with a body that never ends", async () => {
    await connected();
    const sent = call(HOOK, { body: new ReadableStream(), duplex: "half" } as RequestInit);
    await vi.advanceTimersByTimeAsync(LONGEST_BODY_MS);
    expect((await sent).status).toBe(408);
  });

  it("is limited for each address", async () => {
    const gateway = await connected("dana", [KEY, randomId()]);
    for (let count = 0; count < MOST_WEBHOOKS_A_MINUTE; count += 1) await bus.increment(`rate:address:${addressOf(KEY)}:${Math.floor(Date.now() / 60_000)}`, 120);
    expect(await seen(await call(HOOK, { body: "x" }))).toEqual(refusal("too_many_requests"));
    await vi.advanceTimersByTimeAsync(60_000);
    const sent = call(HOOK, { body: "x" });
    let event = await gateway.next();
    while (event?.type === "ping") event = await gateway.next();
    await gateway.answer((event as StreamEvent & Delivery).id);
    expect((await sent).status).toBe(200);
  });
});

describe("an answer", () => {
  it("still counts when what comes after it fails or is slow", async () => {
    const gateway = await connected();
    const subscribe = bus.subscribe.bind(bus);
    vi.spyOn(bus, "subscribe").mockImplementationOnce(async (...its) => {
      await subscribe(...its);
      return { unsubscribe: () => Promise.reject(new Error("private")) };
    });
    const failing = call(HOOK, { body: "x" });
    await gateway.answer((await gateway.delivery()).id, { status: 204 });
    expect((await failing).status).toBe(204);
    vi.spyOn(bus, "subscribe").mockImplementationOnce(() => new Promise(() => {}));
    const slow = call(HOOK, { body: "x" });
    await vi.advanceTimersByTimeAsync(ANSWER_WITHIN_MS);
    expect(await seen(await slow)).toEqual(refusal("unanswered"));
  });

  it("can have the headers of a handshake", async () => {
    const gateway = await connected();
    const sent = call(HOOK, { body: "x" });
    await gateway.answer((await gateway.delivery()).id, { status: 200, headers: [["X-Hook-Secret", "s3cret"], ["WebHook-Allowed-Origin", "*"]] });
    const { headers } = await sent;
    expect([headers.get("X-Hook-Secret"), headers.get("WebHook-Allowed-Origin")]).toEqual(["s3cret", "*"]);
  });

  it.each([
    ["a redirect", { status: 302 }],
    ["no final status", { status: 100 }],
    ["a page", { status: 200, headers: [["Content-Type", "text/html"]] }],
    ["a cookie", { status: 200, headers: [["Set-Cookie", "a=1"]] }],
    ["another address", { status: 200, headers: [["X-Accel-Redirect", "/etc"]] }],
    ["an odd header", { status: 200, headers: [["Retry-After", "1\r\nSet-Cookie: a=1"]] }],
    ["a body that isn't base64", { status: 200, body: "{}" }],
    ["a large body", { status: 200, body: Buffer.alloc(LARGEST_ANSWER_BODY + 1).toString("base64") }],
    ["nothing", null],
  ])("can't have %s", async (_, answer) => {
    expect((await (await connected()).answer(randomId(), answer)).status).toBe(400);
  });

  it("is shown as text that runs nothing", async () => {
    const gateway = await connected();
    const sent = call(HOOK, { body: "x" });
    await gateway.answer((await gateway.delivery()).id, { status: 503, headers: [["Retry-After", "7"]], body: btoa("<script>") });
    const { status, headers } = await sent;
    expect(status).toBe(503);
    expect(Object.fromEntries(headers)).toMatchObject({ "content-type": "text/plain; charset=utf-8", "x-content-type-options": "nosniff", "content-security-policy": expect.stringContaining("sandbox"), "retry-after": "7" });
  });
});

describe("a connection", () => {
  it("asks for the next one early, and delivers to both until it ends", async () => {
    const first = await connected();
    let event: StreamEvent | undefined;
    for (let passed = 0; passed < CONNECTION_MS - RECONNECT_EARLY_MS; passed += PING_INTERVAL_MS / 2) {
      await vi.advanceTimersByTimeAsync(PING_INTERVAL_MS / 2);
      if (passed % PING_INTERVAL_MS) event = await first.next();
    }
    while (event?.type === "ping") event = await first.next();
    expect(event).toEqual(WIRE.reconnect);
    const second = await connected();
    const sent = call(HOOK, { body: "x" });
    const [one, two] = [await first.delivery(), await second.delivery()];
    expect(one.id).toBe(two.id);
    expect((await first.answer(one.id)).status).toBe(200);
    expect((await sent).status).toBe(200);
    await vi.advanceTimersByTimeAsync(RECONNECT_EARLY_MS);
    while (event) event = await first.next();
    const later = call(HOOK, { body: "y" });
    while (event?.type !== "delivery") event = await second.next();
    await second.answer(event.id);
    expect((await later).status).toBe(200);
  });

  it("ends with its token", async () => {
    const gateway = await connected("dana", [KEY], { claims: { exp: Math.floor(Date.now() / 1000) + 40 } });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(await gateway.next()).toEqual(WIRE.reconnect);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(await gateway.next()).toEqual(WIRE.ping);
    expect(await gateway.next()).toBeUndefined();
  });

  it("gives its place to a newer one, also to the one it asked for", async () => {
    const gateways: Gateway[] = [];
    for (let count = 0; count < MOST_CONNECTIONS; count += 1) {
      gateways.push(await connected());
      await vi.advanceTimersByTimeAsync(1);
    }
    gateways.push(await connected());
    expect(await gateways[0]!.next()).toEqual(WIRE.replaced);
    expect(await gateways[0]!.next()).toBeUndefined();
    const sent = call(HOOK, { body: "x" });
    const ids = await Promise.all(gateways.slice(1).map(async (its) => (await its.delivery()).id));
    expect(new Set(ids).size).toBe(1);
    await gateways[6]!.answer(ids[0]!);
    expect((await sent).status).toBe(200);
  });

  it("gives its place up when it's asked to before it has started", async () => {
    const acquire = bus.acquireLease.bind(bus);
    vi.spyOn(bus, "acquireLease").mockImplementation(async (holder, leaseId, seconds) => {
      const leases = await acquire(holder, leaseId, seconds);
      expect(await bus.publish(`connection:${leaseId}`, "replaced")).toBe(1);
      return leases;
    });
    const gateway = await connected();
    expect(await gateway.next()).toEqual(WIRE.replaced);
    expect(await gateway.next()).toBeUndefined();
  });

  it("cuts each connection when messages may have been missed, also one that just opens", async () => {
    let interrupt = (): void => {};
    const listeners = new Set<() => void>();
    vi.spyOn(bus, "onInterrupted").mockImplementation((listener?: () => void) => {
      listeners.add(listener!);
      interrupt = () => [...listeners].forEach((its) => its());
      return () => void listeners.delete(listener!);
    });
    const gateway = await connected();
    interrupt();
    await expect(gateway.next()).rejects.toThrow();
    expect(listeners.size).toBe(0);
    const acquire = bus.acquireLease.bind(bus);
    vi.spyOn(bus, "acquireLease").mockImplementation(async (...its) => {
      interrupt();
      return acquire(...its);
    });
    expect(await seen(await connectAs("dana"))).toEqual(refusal("unavailable"));
    expect(listeners.size).toBe(0);
  });

  it("gives its place up at the next check if it wasn't told", async () => {
    const gateway = await connected();
    for (let count = 0; count < MOST_CONNECTIONS; count++) await bus.acquireLease("connections:account-dana", `9${count}`, 180);
    await vi.advanceTimersByTimeAsync(CHECK_INTERVAL_MS);
    const events = [];
    for (let event; (event = await gateway.next()); ) events.push(event);
    expect(events.at(-1)).toEqual(WIRE.replaced);
  });

  it("leaves out only what doesn't fit when its gateway is slow", async () => {
    const gateway = await connected();
    const all = Array.from({ length: 14 }, () => call(HOOK, { body: new Uint8Array(DEFAULT_MAX_BODY_BYTES) }));
    await vi.advanceTimersByTimeAsync(ANSWER_WITHIN_MS);
    for (const sent of all) expect(await seen(await sent)).toEqual(refusal("unanswered"));
    for (let count = 0; count < 5; count += 1) await gateway.delivery();
    await vi.advanceTimersByTimeAsync(PING_INTERVAL_MS);
    expect(await gateway.next()).toEqual(WIRE.ping);
    const small = call(HOOK, { body: "x" });
    await gateway.answer((await gateway.delivery()).id);
    expect((await small).status).toBe(200);
  });

  it("is cut when its gateway has read nothing for a while", async () => {
    const gateway = await connected();
    const sent = call(HOOK, { body: new Uint8Array(DEFAULT_MAX_BODY_BYTES) });
    await vi.advanceTimersByTimeAsync(CHECK_INTERVAL_MS);
    expect((await sent).status).toBe(503);
    expect(await bus.hasSubscribers(`address:${addressOf(KEY)}`)).toBe(true);
    await vi.advanceTimersByTimeAsync(CHECK_INTERVAL_MS);
    expect(await seen(await call(HOOK, { body: "x" }))).toEqual(refusal("disconnected"));
    await expect(gateway.next()).rejects.toThrow();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("fits in the time Vercel gives it", () => {
    const { functions } = JSON.parse(readFileSync(join(import.meta.dirname, "../vercel.json"), "utf8"));
    expect(functions["api/index.ts"]).toMatchObject({ supportsCancellation: true });
    expect(CONNECTION_MS + 10_000).toBeLessThan(functions["api/index.ts"].maxDuration * 1000);
  });
});

describe("a suspended account", () => {
  it("is disconnected at once, and stays out until it's allowed again", async () => {
    const gateway = await connected();
    const other = await connected("robin", [randomId()]);
    expect(await (await moderate("suspend", { account: "account-dana" })).json()).toMatchObject({ account: { is_suspended: true } });
    await expect(gateway.next()).rejects.toThrow();
    expect(await seen(await call(HOOK, { body: "x" }))).toEqual(refusal("disconnected"));
    expect(await seen(await connectAs("dana"))).toEqual(refusal("suspended"));
    expect(await seen(await gateway.answer(randomId()))).toEqual(refusal("suspended"));
    await vi.advanceTimersByTimeAsync(PING_INTERVAL_MS);
    expect(await other.next()).toEqual(WIRE.ping);
    await moderate("unsuspend", { account: "account-dana" });
    await connected();
  });

  it("is known by its GitHub account too, and one of both is enough to lift it", async () => {
    await moderate("suspend", { account: "account-dana" });
    await moderate("suspend", { account: "account-dana", github_id: 4, reason: "spam" });
    expect(await seen(await connectAs("dana", [KEY], { claims: { sub: "account-new" } }))).toEqual(refusal("suspended"));
    await moderate("unsuspend", { account: "account-dana" });
    await connected("dana", [KEY], { claims: { sub: "account-new" } });
  });

  it("is found by the next check if it wasn't told", async () => {
    const gateway = await connected();
    await bus.saveSuspension("suspended:account:account-dana", "{}");
    await vi.advanceTimersByTimeAsync(60_000);
    await expect((async () => { while (await gateway.next()); })()).rejects.toThrow();
  });

  it("is only for the operator to decide", async () => {
    for (const token of [undefined, "wrong", await tokenOf("dana")]) expect((await moderate("suspend", { account: "a" }, token ?? "")).status).toBe(401);
    for (const who of [{}, { account: "" }, { github_id: "4" }, null]) expect((await moderate("suspend", who)).status).toBe(400);
  });
});

it("fails closed while its bus is away, and logs nothing of a webhook", async () => {
  const gateway = await connected();
  for (const name of ["hasSubscribers", "findSuspensions", "ping", "renewLease"] as const) vi.spyOn(bus, name).mockRejectedValue(new Error(`private ${addressOf(KEY)}`));
  expect(await seen(await call(`${HOOK}?private`, { body: "private", headers: { "X-Private": "private" } }))).toEqual(refusal("unavailable"));
  expect(await seen(await connectAs("dana"))).toEqual(refusal("unavailable"));
  expect(await seen(await gateway.answer(randomId()))).toEqual(refusal("unavailable"));
  expect(await seen(await call("/v1/health", { method: "GET" }))).toEqual(refusal("unavailable"));
  await vi.advanceTimersByTimeAsync(60_000);
  await expect((async () => { while (await gateway.next()); })()).rejects.toThrow();
  expect(logged).toContain("request_failed");
  for (const text of ["private", addressOf(KEY), KEY]) expect(logged).not.toContain(text);
});

it("cleans up only for the cron job", async () => {
  const cleanUp = vi.spyOn(bus, "cleanUp");
  for (const token of ["", "wrong", ADMIN]) expect((await call("/cron/cleanup", { method: "GET", token })).status).toBe(401);
  const { cronSecret: _, ...withoutCron } = CONFIG;
  const other = new WebhookRelayService(withoutCron, bus);
  expect((await other.handle(new Request(`${ORIGIN}/cron/cleanup`, { headers: { Authorization: "Bearer undefined" } }))).status).toBe(401);
  expect(cleanUp).not.toHaveBeenCalled();
  expect(await (await call("/cron/cleanup", { method: "GET", token: CRON })).json()).toEqual({ ok: true });
  expect(cleanUp).toHaveBeenCalledOnce();
});

describe("on a server of one's own", () => {
  let url: string;
  let close: () => void;
  beforeEach(async () => {
    vi.useRealTimers();
    const server = nodeServer(service);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    close = () => {
      server.closeAllConnections();
      server.close();
    };
  });
  afterEach(() => close());

  it("streams deliveries as they come, and notices when the gateway leaves", async () => {
    expect(await (await fetch(`${url}/v1/health`)).json()).toEqual({ ok: true });
    const leaving = new AbortController();
    const token = await tokenOf("dana");
    const response = await fetch(`${url}/v1/connect`, { method: "POST", headers: { Authorization: `Bearer ${token}` }, body: JSON.stringify({ keys: [KEY] }), signal: leaving.signal });
    const gateway = new Gateway(response, token);
    expect(await gateway.next()).toEqual(WIRE.ready);
    const sent = fetch(url + new URL(HOOK).pathname, { method: "POST", body: "x" });
    await gateway.answer((await gateway.delivery()).id);
    expect(await (await sent).json()).toEqual({ ok: true });
    leaving.abort();
    await vi.waitFor(async () => expect((await fetch(url + new URL(HOOK).pathname, { method: "POST", body: "x" })).status).toBe(503));
    expect(logged).toBe("");
  });

  it("keeps nothing of a gateway that leaves while it connects", async () => {
    const { promise: mayGoOn, resolve: goOn } = Promise.withResolvers<void>();
    const acquire = bus.acquireLease.bind(bus);
    const asked = vi.spyOn(bus, "acquireLease").mockImplementation(async (...its) => {
      await mayGoOn;
      return acquire(...its);
    });
    const leaving = new AbortController();
    const response = fetch(`${url}/v1/connect`, { method: "POST", headers: { Authorization: `Bearer ${await tokenOf("dana")}` }, body: JSON.stringify({ keys: [KEY] }), signal: leaving.signal });
    await vi.waitFor(() => expect(asked).toHaveBeenCalled());
    leaving.abort();
    await expect(response).rejects.toThrow();
    await new Promise((done) => setTimeout(done, 50));
    goOn();
    await vi.waitFor(async () => expect(await bus.hasSubscribers(`address:${addressOf(KEY)}`)).toBe(false));
    expect(await acquire("connections:account-dana", "next", 1)).toEqual(["next"]);
  });

  it("takes all headers that fit its own limit", async () => {
    const sent = (size: number) => fetch(url + new URL(HOOK).pathname, { method: "POST", body: "x", headers: { "X-Long": "x".repeat(size) } });
    await connected();
    expect(await (await sent(LARGEST_HEADERS)).json()).toMatchObject({ code: "headers_too_large" });
  });

  it.each([["isn't connected", 503], ["gets too much", 413]])("answers a sender of a large body when the gateway %s", async (_, status) => {
    if (status === 413) await connected();
    const { port } = new URL(url);
    const socket = connectTo(Number(port), "127.0.0.1");
    const size = 3 * 1024 * 1024;
    socket.write(`POST ${new URL(HOOK).pathname} HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n${size.toString(16)}\r\n`);
    socket.write(Buffer.alloc(size));
    socket.end("\r\n0\r\n\r\n");
    let answer = "";
    for await (const chunk of socket) answer += chunk;
    expect(answer).toMatch(new RegExp(`^HTTP/1.1 ${status} `));
  });
});

describe("its settings", () => {
  const DIRECT = "postgresql://x:y@ep-one-1.us-east-1.aws.neon.tech/relay?sslmode=require";
  const POOLED = "postgresql://x:y@ep-one-1-pooler.us-east-1.aws.neon.tech/relay?sslmode=require";
  const DATABASE = { DATABASE_URL: POOLED, DATABASE_URL_UNPOOLED: DIRECT, ENCRYPTION_SECRET: ADMIN };
  const ENV = { PUBLIC_URL: ORIGIN, ALLOWED_GITHUB_IDS: "1, 22", ADMIN_SECRET: ADMIN };

  it("has defaults for what's optional", () => {
    expect(configFromEnv(ENV)).toMatchObject({ allowedGitHubIds: new Set([1, 22]), maxBodyBytes: 1024 * 1024 });
    expect(configFromEnv(ENV)).not.toHaveProperty("database");
    expect(configFromEnv({ ...ENV, ALLOWED_GITHUB_IDS: "*", MAX_BODY_BYTES: "2048", CRON_SECRET: CRON, ...DATABASE })).toMatchObject({
      allowedGitHubIds: "everyone",
      maxBodyBytes: 2048,
      cronSecret: CRON,
      database: { url: POOLED, directUrl: DIRECT, encryptionSecret: ADMIN },
    });
    expect(configFromEnv({ ...ENV, DATABASE_URL: DIRECT, ENCRYPTION_SECRET: ADMIN }).database).toMatchObject({ url: DIRECT, directUrl: DIRECT });
  });

  it.each([
    ["an address with a path", { PUBLIC_URL: `${ORIGIN}/` }],
    ["no list of who may connect", { ALLOWED_GITHUB_IDS: "" }],
    ["names instead of numbers", { ALLOWED_GITHUB_IDS: "dana" }],
    ["a short secret", { ADMIN_SECRET: "short" }],
    ["a short secret for cleaning up", { CRON_SECRET: "short" }],
    ["a database without encryption", { DATABASE_URL: DIRECT }],
    ["another kind of database", { ...DATABASE, DATABASE_URL: "https://db.example.com" }],
    ["only a pooled database", { ...DATABASE, DATABASE_URL_UNPOOLED: "" }],
    ["a pooled database to listen on", { ...DATABASE, DATABASE_URL_UNPOOLED: POOLED }],
    ["a pooled host in the parameters", { ...DATABASE, DATABASE_URL_UNPOOLED: `${DIRECT}&host=ep-one-1-pooler.neon.tech` }],
    ["only a direct database", { ...DATABASE, DATABASE_URL: "" }],
    ["a body limit above what Vercel takes", { MAX_BODY_BYTES: "5000000" }],
  ])("doesn't start with %s", (_, changes) => {
    expect(() => configFromEnv({ ...ENV, ...changes })).toThrow();
  });
});
