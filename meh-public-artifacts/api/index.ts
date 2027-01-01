import { configFromEnv } from "../src/config.ts";
import { postgres } from "../src/database.ts";
import { PublishingService } from "../src/service.ts";
import { vercelBlobStore } from "../src/stores/vercel_blob.ts";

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
  if (!url) throw new Error("Set DATABASE_URL");
  return PublishingService.start({ config: configFromEnv(process.env), database: postgres(url), store: vercelBlobStore() });
}

export default {
  async fetch(request: Request): Promise<Response> {
    try {
      return await (await service()).handle(request);
    } catch (error) {
      console.error("start_failed", error);
      return Response.json({ code: "unavailable", error: "Publishing doesn’t work right now." }, { status: 503, headers: { "Cache-Control": "no-store" } });
    }
  },
};
