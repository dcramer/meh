import { join } from "node:path";
import type { ErrorEvent, EventHint, NodeOptions, StackFrame } from "@sentry/node";
import type { Database, Query } from "./database.ts";

type Sdk = typeof import("@sentry/node");
type Transport = ReturnType<Sdk["createTransport"]>;
type Envelope = Parameters<Transport["send"]>[0];
type Json = Record<string, unknown>;
type Attributes = Partial<Record<(typeof OUR_ATTRIBUTES)[number], string | number>>;

const OUR_ATTRIBUTES = [
  "db.system.name",
  "db.query.summary",
  "http.request.method",
  "http.response.status_code",
  "http.route",
  "meh.action",
  "meh.code",
  "meh.deleted",
  "meh.outcome",
] as const;
const SDK_ATTRIBUTES = [
  "sentry.environment",
  "sentry.op",
  "sentry.origin",
  "sentry.release",
  "sentry.sample_rate",
  "sentry.sdk.name",
  "sentry.sdk.version",
  "sentry.segment.id",
  "sentry.segment.name",
  "sentry.segment.name.source",
  "sentry.timestamp.sequence",
  "sentry.trace.parent_span_id",
  "sentry.trace_lifecycle",
];
const ATTRIBUTES = [...OUR_ATTRIBUTES, ...SDK_ATTRIBUTES];
const TRACE = ["trace_id", "span_id", "parent_span_id"];
const ITEM_FIELDS: Record<string, string[]> = {
  span: [...TRACE, "name", "start_timestamp", "end_timestamp", "status", "is_segment"],
  log: [...TRACE, "timestamp", "level", "severity_number", "body"],
  trace_metric: [...TRACE, "timestamp", "name", "type", "unit", "value"],
};

const KNOWN_MESSAGES = new Set([
  "Connection terminated",
  "Connection terminated due to connection timeout",
  "Connection terminated unexpectedly",
  "The operation was aborted due to timeout",
  "fetch failed",
  "timeout exceeded when trying to connect",
]);
const CODE = /^(?:E[A-Z]{2,20}|EAI_[A-Z]{2,20}|(?:ERR|UND_ERR)_[A-Z0-9_]{2,60}|[0-9A-Z]{5})$/;
const UNAVAILABLE = /^(?:E(?:CONN(?:REFUSED|RESET|ABORTED)|TIMEDOUT|NOTFOUND|AI_AGAIN|PIPE|HOSTUNREACH|NETUNREACH)|UND_ERR_\w+|(?:08|53|57P)\w+)$/;
const CLASS_NAME = /^[A-Za-z]\w{1,60}$/;
const STACK_HEADER = /^[\w$]+(?: \[\w+\])?/;
const DEEPEST_CAUSE = 4;
const LONGEST_SEND_MS = 5_000;
const MOST_UNSENT = 512;
const ROOT = join(import.meta.dirname, "..");

let sdk: Sdk | undefined;
const failedIn = new WeakMap<object, string>();
const cleaned = new WeakSet<object>();

export class ReportableError extends Error {}
export class RequestInterruptedError extends Error {}

export async function startTelemetry(env: NodeJS.ProcessEnv, untraced: readonly string[]): Promise<void> {
  const dsn = env.SENTRY_DSN?.trim();
  if (!dsn) return;
  try {
    const loaded = await import("@sentry/node");
    loaded.initWithoutDefaultIntegrations({
      dsn,
      release: env.SENTRY_RELEASE?.trim() || env.VERCEL_GIT_COMMIT_SHA,
      environment: env.SENTRY_ENVIRONMENT?.trim() || env.VERCEL_ENV || "production",
      integrations: [loaded.onUncaughtExceptionIntegration()],
      enableRuntimeChannelInjection: false,
      spotlight: false,
      maxBreadcrumbs: 0,
      dataCollection: {
        userInfo: false,
        cookies: false,
        httpHeaders: { request: false, response: false },
        httpBodies: [],
        urlQueryParams: false,
        genAI: { inputs: false, outputs: false },
        databaseQueryData: false,
        stackFrameVariables: false,
        frameContextLines: 0,
      },
      tracesSampler: ({ name }) => (untraced.includes(name) ? 0 : 1),
      beforeSend: describeError,
      transport: (options) => allowlisted(fetchTransport(loaded, options)),
    });
    sdk = loaded;
  } catch {
    console.error("telemetry_failed");
  }
}

export function traceRequest(request: Request, route: string, run: () => Promise<Response>): Promise<Response> {
  if (!sdk) return run();
  const { startNewTrace, startSpan, withIsolationScope } = sdk;
  return withIsolationScope((scope) => {
    scope.setTransactionName(route);
    const attributes = { "http.route": route, "sentry.segment.name.source": "route" } as const;
    return startNewTrace(() =>
      startSpan({ name: route, op: "http.server", attributes }, async (span) => {
        const response = await run();
        span.setAttribute("http.response.status_code", response.status);
        if (response.status >= 500) span.setStatus({ code: 2, message: "internal_error" });
        return response;
      }),
    );
  });
}

export async function traceCall<T>(name: string, op: string, attributes: Attributes, run: () => Promise<T>): Promise<T> {
  if (!sdk) return run();
  return sdk.startSpan({ name, op, attributes, onlyIfParent: true }, async () => {
    try {
      return await run();
    } catch (error) {
      if (error instanceof Error && !failedIn.has(error)) failedIn.set(error, op);
      throw error;
    }
  });
}

export function tracedDatabase<Its extends Database>(database: Its): Database {
  const trace = <T>(summary: string, run: () => Promise<T>): Promise<T> =>
    traceCall(summary, "db", { "db.system.name": "postgresql", "db.query.summary": summary }, run);
  const traced =
    (query: Query): Query =>
    <Row>(text: string, values?: unknown[]) =>
      trace(summaryOf(text), () => query<Row>(text, values));
  return {
    query: traced(database.query),
    transaction: (run) => trace("transaction", () => database.transaction((query) => run(traced(query)))),
  };
}

function summaryOf(text: string): string {
  const [verb = ""] = /^\w+/.exec(text.trim()) ?? [];
  const [, table = ""] = /\b(?:FROM|INTO|UPDATE|TABLE|ON)\s+(?:IF NOT EXISTS\s+)?([a-z_]+)/.exec(text) ?? [];
  return `${verb} ${table}`.trim();
}

export function captureError(operation: string, error: unknown): void {
  if (error instanceof RequestInterruptedError) return;
  sdk?.captureException(error, { tags: { operation } });
}

export function log(level: "info" | "warn", event: string, attributes: Attributes = {}): void {
  sdk?.logger[level](event, attributes);
}

export function count(metric: string, attributes: Attributes): void {
  sdk?.metrics.count(metric, 1, { attributes });
}

export async function monitorDaily<T>(monitorSlug: string, longestMinutes: number, run: () => Promise<T>): Promise<T> {
  if (!sdk) return run();
  const { captureCheckIn } = sdk;
  const monitor = { schedule: { type: "interval", value: 1, unit: "day" }, checkinMargin: 60, maxRuntime: longestMinutes } as const;
  const checkInId = captureCheckIn({ monitorSlug, status: "in_progress" }, monitor);
  const from = performance.now();
  const finish = (status: "ok" | "error") => captureCheckIn({ checkInId, monitorSlug, status, duration: (performance.now() - from) / 1000 }, monitor);
  try {
    const result = await run();
    finish("ok");
    return result;
  } catch (error) {
    finish("error");
    throw error;
  }
}

export function codeOf(error: unknown): string | undefined {
  const code = error instanceof Error ? (error as NodeJS.ErrnoException).code : undefined;
  return typeof code === "string" && CODE.test(code) ? code : undefined;
}

function classOf(error: unknown): string {
  if (!(error instanceof Error)) return "NotAnError";
  const name = /^error$/i.test(error.name) ? error.constructor.name : error.name;
  return CLASS_NAME.test(name) ? name : "Error";
}

function reasonOf(error: Error): string | undefined {
  return error instanceof ReportableError || KNOWN_MESSAGES.has(error.message) ? error.message : codeOf(error);
}

function framesOf(error: Error | null | undefined): StackFrame[] {
  const { stack = "", message } = error ?? {};
  const [errorClass] = STACK_HEADER.exec(stack) ?? [];
  const header = message ? `${errorClass}: ${message}\n` : `${errorClass}\n`;
  return sdk && stack.startsWith(header) ? sdk.defaultStackParser(stack.slice(header.length)) : [];
}

function describeError(event: ErrorEvent, { originalException, syntheticException }: EventHint): ErrorEvent {
  const reasons: string[] = [];
  let dependency: string | undefined;
  let at = originalException;
  for (let depth = 0; at instanceof Error && depth < DEEPEST_CAUSE; depth++, at = at.cause) {
    const reason = reasonOf(at);
    if (reason) reasons.push(reason);
    dependency ??= failedIn.get(at);
  }
  const mechanism = event.exception?.values?.[0]?.mechanism;
  const frames = framesOf(originalException instanceof Error ? originalException : syntheticException);
  event.exception = { values: [{ type: classOf(originalException), value: reasons.join(" < ") || "Message withheld", stacktrace: { frames }, ...(mechanism ? { mechanism } : {}) }] };
  const reason = reasons.at(-1);
  if (dependency && reason && (UNAVAILABLE.test(reason) || KNOWN_MESSAGES.has(reason))) {
    event.tags = { ...event.tags, dependency };
    event.fingerprint = [dependency, reason];
  }
  cleaned.add(event);
  return event;
}

const pick = (from: unknown, keys: readonly string[]): Json =>
  Object.fromEntries(keys.filter((key) => (from as Json | undefined)?.[key] !== undefined).map((key) => [key, (from as Json)[key]]));

function frameOf({ function: name, filename = "", lineno, colno }: StackFrame): Json {
  const path = filename.replace(/^file:\/\//, "");
  const dependency = path.lastIndexOf("node_modules/");
  const isOurs = dependency < 0 && path.startsWith(`${ROOT}/`);
  const shown = isOurs ? path.slice(ROOT.length + 1) : dependency >= 0 ? path.slice(dependency) : path.startsWith("node:") ? path : "unknown";
  return pick({ function: name, filename: shown, lineno, colno, in_app: isOurs }, ["function", "filename", "lineno", "colno", "in_app"]);
}

const sdkOf = (from: unknown): Json => ({ ...pick(from, ["name", "version"]), settings: { infer_ip: "never" } });

function allowedEvent(event: ErrorEvent): Json | undefined {
  if (!cleaned.has(event)) return undefined;
  return {
    ...pick(event, ["event_id", "timestamp", "level", "platform", "environment", "release", "transaction", "fingerprint"]),
    tags: pick(event.tags, ["operation", "dependency"]),
    contexts: { trace: pick(event.contexts?.trace, TRACE) },
    sdk: sdkOf(event.sdk),
    exception: {
      values: event.exception?.values?.map((thrown) => ({
        ...pick(thrown, ["type", "value"]),
        mechanism: pick(thrown.mechanism, ["type", "handled"]),
        stacktrace: { frames: thrown.stacktrace?.frames?.map(frameOf) ?? [] },
      })),
    },
  };
}

function allowedPayload(type: string, payload: unknown): Json | undefined {
  const fields = ITEM_FIELDS[type];
  if (fields) {
    const { items, version } = payload as { items: Json[]; version?: number };
    return { ...(version === undefined ? {} : { version }), items: items.map((item) => ({ ...pick(item, fields), attributes: pick(item.attributes, ATTRIBUTES) })) };
  }
  if (type === "event") return allowedEvent(payload as ErrorEvent);
  if (type === "check_in") {
    const { contexts } = payload as { contexts?: Json };
    return { ...pick(payload, ["check_in_id", "monitor_slug", "status", "duration", "release", "environment", "monitor_config"]), contexts: { trace: pick(contexts?.trace, TRACE) } };
  }
  if (type === "client_report") return pick(payload, ["timestamp", "discarded_events"]);
  return undefined;
}

function allowedEnvelope([headers, items]: Envelope): Envelope {
  const { sdk: sender, trace } = headers as Json;
  const allowed = (items as [Json, unknown][]).flatMap(([header, payload]) => {
    const its = allowedPayload(String(header.type), payload);
    return its ? [[pick(header, ["type", "item_count", "content_type"]), its]] : [];
  });
  const traceFields = ["trace_id", "public_key", "release", "environment", "transaction", "sampled", "sample_rate", "sample_rand", "org_id"];
  return [{ ...pick(headers, ["event_id", "sent_at"]), sdk: pick(sender, ["name", "version"]), ...(trace ? { trace: pick(trace, traceFields) } : {}) }, allowed] as unknown as Envelope;
}

function allowlisted(transport: Transport): Transport {
  return {
    flush: (timeout) => transport.flush(timeout),
    send: async (envelope) => {
      const allowed = allowedEnvelope(envelope);
      return allowed[1].length ? transport.send(allowed) : {};
    },
  };
}

function fetchTransport({ createTransport }: Sdk, options: Parameters<NonNullable<NodeOptions["transport"]>>[0]): Transport {
  return createTransport({ ...options, bufferSize: MOST_UNSENT }, async ({ body }) => {
    const answer = await fetch(options.url, { method: "POST", body: body as BodyInit, headers: options.headers ?? {}, signal: AbortSignal.timeout(LONGEST_SEND_MS) });
    await answer.body?.cancel();
    return { statusCode: answer.status, headers: { "x-sentry-rate-limits": answer.headers.get("X-Sentry-Rate-Limits"), "retry-after": answer.headers.get("Retry-After") } };
  });
}
