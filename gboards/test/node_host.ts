import { serve } from "../src/hosts/node/serve.ts";
import { readSettings } from "../src/hosts/node/settings.ts";

const { stop } = await serve(readSettings(process.env), "public", JSON.parse(process.env.LIMITS!));
process.once("SIGTERM", () => void stop().then(() => process.exit(0)));
process.send!("ready");
