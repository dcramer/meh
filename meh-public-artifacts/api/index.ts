import { configFromEnv } from "../src/config.ts";
import { postgres } from "../src/database.ts";
import { PublishingService, routeOf, UNTRACED_ROUTES } from "../src/service.ts";
import { vercelBlobStore } from "../src/stores/vercel_blob.ts";
import { captureError, ReportableError, startTelemetry, traceRequest } from "../src/telemetry.ts";

await startTelemetry(process.env, UNTRACED_ROUTES);

let starting: Promise<PublishingService> | undefined;

function service(): Promise<PublishingService> {
  starting ??= start().catch((error) => {
    starting = undefined;
    throw error;
  });
  return starting;
}

async function start(): Promise<PublishingService> {
  const url = process.env.DATABASE_URL;
  if (!url) throw new ReportableError("Set DATABASE_URL");
  return PublishingService.start({ config: configFromEnv(process.env), database: postgres(url), store: vercelBlobStore() });
}

export default {
  fetch: (request: Request): Promise<Response> =>
    traceRequest(request, routeOf(request), async () => {
      try {
        return await (await service()).handle(request);
      } catch (error) {
        console.error("start_failed", error);
        captureError("start_failed", error);
        return Response.json({ code: "unavailable", error: "Publishing doesn’t work right now." }, { status: 503, headers: { "Cache-Control": "no-store" } });
      }
    }),
};
