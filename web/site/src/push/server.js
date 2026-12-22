import http from "node:http";
import { fromEnv } from "./config.js";

const port = Number(process.env.PORT || 8787);
const { relay, apns } = fromEnv();
const server = http.createServer((req, res) => {
  relay.route(req, res);
});

server.listen(port, "127.0.0.1", () => {
  console.log(`meh push relay listening on http://127.0.0.1:${port}`);
});

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    apns.close();
    server.close(() => process.exit(0));
  });
}
