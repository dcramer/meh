import { configFromEnv } from "../src/config.ts";
import { postgres } from "../src/database.ts";
import { IdentityService, routeOf, UNTRACED_ROUTES } from "../src/service.ts";
import { captureError, ReportableError, startTelemetry, traceRequest } from "../src/telemetry.ts";

await startTelemetry(process.env, UNTRACED_ROUTES);

let starting: Promise<IdentityService> | undefined;

function service(): Promise<IdentityService> {
  starting ??= start().catch((error) => {
    starting = undefined;
    throw error;
  });
  return starting;
}

async function start(): Promise<IdentityService> {
  const url = process.env.DATABASE_URL;
  if (!url) throw new ReportableError("Set DATABASE_URL");
  return IdentityService.start({ config: configFromEnv(process.env), database: postgres(url) });
}

export default {
  fetch: (request: Request): Promise<Response> =>
    traceRequest(request, routeOf(request), async () => {
      try {
        return await (await service()).handle(request);
      } catch (error) {
        console.error("start_failed", error);
        captureError("start_failed", error);
        return Response.json({ error: "temporarily_unavailable" }, { status: 503, headers: { "Cache-Control": "no-store" } });
      }
    }),
};
