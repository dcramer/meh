import { createPrivateKey, randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";

const API = process.env.SETUP_GITHUB_API ?? "https://api.github.com";
const PORT = Number(process.env.SETUP_PORT ?? 8788);
const out = process.env.SETUP_OUT ?? ".dev.vars";
const settings = readFileSync("wrangler.jsonc", "utf8");
const setting = (name) => new RegExp(`"${name}":\\s*"([^"]+)"`).exec(settings)?.[1];
const publicUrl = new URL(process.env.PUBLIC_URL ?? setting("PUBLIC_URL")).origin;
const organization = process.argv[2];
const here = new URL(process.env.SETUP_URL ?? `http://localhost:${PORT}`).origin;
const state = randomBytes(24).toString("hex");
const isOnline = publicUrl.startsWith("https:");

if (existsSync(out)) {
  console.error(`${out} is there already, with the keys of an app. Move it away first to make another.`);
  process.exit(1);
}

const manifest = {
  name: "gboards",
  url: publicUrl,
  description: "Shows the agents working on a repository what each other do.",
  redirect_url: `${here}/created`,
  callback_urls: [`${publicUrl}/callback`],
  setup_url: `${publicUrl}/sign-in`,
  setup_on_update: true,
  public: true,
  default_permissions: { metadata: "read" },
  default_events: [],
  request_oauth_on_install: false,
  ...(isOnline ? { hook_attributes: { url: `${publicUrl}/webhook`, active: true } } : {}),
};

const escape = (value) => value.replace(/[&<>"']/g, (letter) => `&#${letter.charCodeAt(0)};`);
const page = (title, body) =>
  `<!doctype html><html lang="en"><meta charset="utf-8"><title>${escape(title)}</title><style>body{font:16px/1.5 system-ui;max-width:34rem;margin:12vh auto;padding:0 1.5rem;color-scheme:light dark}button{font:inherit;padding:.4rem .8rem}</style><h1>${escape(title)}</h1>${body}</html>`;
const register = `https://github.com/${organization ? `organizations/${encodeURIComponent(organization)}/` : ""}settings/apps/new?state=${state}`;

let isUsed = false;
const server = createServer(async (request, response) => {
  const url = new URL(request.url, here);
  const send = (status, body) => {
    response.writeHead(status, {
      "Content-Type": "text/html; charset=utf-8",
      "Cache-Control": "no-store",
      "Referrer-Policy": "origin",
      "X-Frame-Options": "DENY",
    });
    response.end(body);
  };
  if (request.headers.host !== new URL(here).host) return send(421, page("Wrong address", ""));
  if (url.pathname === "/")
    return send(
      200,
      page(
        "Create the board's GitHub app",
        `<p>It may only see who can push to the repositories it's installed on. GitHub asks you for a name, and then sends its keys to this computer.</p>
         <form method="post" action="${escape(register)}"><input type="hidden" name="manifest" value="${escape(JSON.stringify(manifest))}"><button>Continue to GitHub</button></form>`,
      ),
    );
  if (url.pathname !== "/created") return send(404, page("Nothing here", ""));
  const code = url.searchParams.get("code");
  if (url.searchParams.get("state") !== state || !code || isUsed)
    return send(400, page("This isn't the answer we asked for", `<p>Open <a href="/">${here}</a> and start again.</p>`));
  isUsed = true;
  try {
    const answer = await fetch(`${API}/app-manifests/${encodeURIComponent(code)}/conversions`, {
      method: "POST",
      headers: { Accept: "application/vnd.github+json", "User-Agent": "gboards", "X-GitHub-Api-Version": "2022-11-28" },
    });
    if (!answer.ok) throw new Error(`GitHub answered ${answer.status}`);
    const app = await answer.json();
    const key = createPrivateKey(app.pem).export({ type: "pkcs8", format: "der" }).toString("base64");
    const kept = {
      GITHUB_CLIENT_ID: app.client_id,
      GITHUB_CLIENT_SECRET: app.client_secret,
      GITHUB_PRIVATE_KEY: key,
      GITHUB_APP_SLUG: app.slug,
      ...(app.webhook_secret ? { GITHUB_WEBHOOK_SECRET: app.webhook_secret } : {}),
    };
    writeFileSync(out, Object.entries(kept).map(([name, value]) => `${name}="${value}"\n`).join(""), { mode: 0o600, flag: "wx" });
    const install = `https://github.com/apps/${encodeURIComponent(app.slug)}/installations/new`;
    send(200, page("The app is ready", `<p>Its keys are in <code>${escape(out)}</code>.</p><p><a href="${escape(install)}">Install it on a repository</a>. If someone else administers that repository, send them this link:</p><p><code>${escape(install)}</code></p>`));
    console.log(`Its keys are in ${out}. Install it on a repository: ${install}`);
    server.close();
    server.closeIdleConnections();
  } catch (error) {
    isUsed = false;
    console.error(`That didn't work: ${error.message}`);
    send(502, page("That didn't work", `<p>${escape(error.message)}. Open <a href="/">${here}</a> to try again.</p>`));
  }
});
server.listen(PORT, "127.0.0.1", () => console.log(`Open ${here} to create the app for ${publicUrl}`));
