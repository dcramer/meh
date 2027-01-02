import { attachDatabasePool, waitUntil } from "@vercel/functions";
import { connectPostgres } from "../src/buses/postgres.ts";
import { configFromEnv } from "../src/config.ts";
import { logFailure, ReportableError } from "../src/log.ts";
import { WebhookRelayService } from "../src/service.ts";

let starting: Promise<WebhookRelayService> | undefined;

function service(): Promise<WebhookRelayService> {
  starting ??= start().catch((error) => {
    starting = undefined;
    throw error;
  });
  return starting;
}

async function start(): Promise<WebhookRelayService> {
  const config = configFromEnv(process.env);
  if (!config.database) throw new ReportableError("Set DATABASE_URL");
  if (!config.cronSecret) throw new ReportableError("Set CRON_SECRET");
  return new WebhookRelayService(config, await connectPostgres(config.database, attachDatabasePool), waitUntil);
}

export default {
  async fetch(request: Request): Promise<Response> {
    try {
      return await (await service()).handle(request);
    } catch (error) {
      logFailure("start_failed", error);
      return Response.json(
        { code: "unavailable", error: "The webhook relay is temporarily unavailable. Try again in a minute." },
        { status: 503, headers: { "Cache-Control": "no-store", "Retry-After": "30" } },
      );
    }
  },
};
