import { randomUUID } from "node:crypto";
import { ReportableError } from "./telemetry.ts";

export interface Report {
  link: string;
  message: string;
  email?: string;
}

export type SendReport = (report: Report) => Promise<void>;

export interface SentryDsn {
  endpoint: string;
  key: string;
}

const LONGEST_MS = 10_000;

export function parseDsn(text: string): SentryDsn {
  const at = URL.canParse(text) ? new URL(text) : undefined;
  const project = at && /^(.*)\/(\d+)$/.exec(at.pathname);
  if (at?.protocol !== "https:" || !at.username || !project) throw new ReportableError("SENTRY_DSN has to be a DSN, such as https://key@o1.ingest.us.sentry.io/2");
  return { endpoint: `https://${at.host}${project[1]}/api/${project[2]}/envelope/`, key: at.username };
}

export function sentryFeedback({ endpoint, key }: SentryDsn, now: () => number, fetcher: typeof fetch = fetch): SendReport {
  return async ({ link, message, email }) => {
    const eventId = randomUUID().replaceAll("-", "");
    const event = {
      event_id: eventId,
      timestamp: now() / 1000,
      platform: "node",
      contexts: { feedback: { message, url: link, ...(email ? { contact_email: email } : {}) } },
    };
    const lines = [{ event_id: eventId, sent_at: new Date(now()).toISOString() }, { type: "feedback" }, event];
    const answer = await fetcher(endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/x-sentry-envelope",
        "X-Sentry-Auth": `Sentry sentry_version=7, sentry_key=${key}, sentry_client=meh-public-artifacts/1.0`,
      },
      body: lines.map((line) => JSON.stringify(line)).join("\n"),
      signal: AbortSignal.timeout(LONGEST_MS),
    });
    if (!answer.ok) throw new ReportableError(`Sentry answered ${answer.status}`);
  };
}
