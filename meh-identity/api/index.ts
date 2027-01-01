import { configFromEnv } from "../src/config.ts";
import { postgres } from "../src/database.ts";
import { IdentityService } from "../src/service.ts";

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
  if (!url) throw new Error("Set DATABASE_URL");
  return IdentityService.start({ config: configFromEnv(process.env), database: postgres(url) });
}

export default {
  async fetch(request: Request): Promise<Response> {
    try {
      return await (await service()).handle(request);
    } catch (error) {
      console.error("start_failed", error);
      return Response.json({ error: "temporarily_unavailable" }, { status: 503, headers: { "Cache-Control": "no-store" } });
    }
  },
};
