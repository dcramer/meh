# meh-public-artifacts

Hosts the pages people share from [meh](https://meh.tools), at `mehusercontent.com` or on your own server. Publishing needs a sign-in at [`id.meh.tools`](../meh-identity/README.md), so every link has an owner.

It needs a **registrable domain of its own**, never a subdomain of another app's, since it serves other people's HTML.

## How it works

- `POST /api/publish` takes a gzipped HTML page and answers with a secret link that lasts 30 days. `PUT` and `DELETE /api/publish/<token>` are for its owner only.
- Each write carries an access token of `id.meh.tools`, signed with ML-DSA-65. The public keys are in `meh-public-artifacts/src/identity_issuer.ts`, so nothing is fetched to check one.
- Postgres says who owns a link, if it's still there and where its page is. Each upload has its own blob, which is never overwritten or linked to, so a link that's taken down is gone within a minute.
- `/s/<token>` shows the page in a sandboxed frame, with a way to report it. Browsers that support `Connection-Allowlist`, such as Chrome 159, block every connection from the frame. In others, such as Firefox, a page can use WebRTC to learn the visitor's IP address and send out what they type. Reports go to Sentry as user feedback, five a day for each link.
- `GET /api/cron/cleanup` deletes what nobody links to anymore.

Links from before sign-ins live under `v1/`. They're served until they're 30 days old and can only be taken down. Once the last one has expired, delete `meh-public-artifacts/src/legacy_links.ts`.

## Take a link down

`node scripts/moderate.mjs` in the root of this repository says who published a link, removes it, or blocks who did and removes all their links.

## Deploy on Vercel

1. Create a project with the root directory `meh-public-artifacts`. Attach a public Blob store and a Postgres database, which set `BLOB_READ_WRITE_TOKEN` and `DATABASE_URL`.
2. Set these variables:

| Variable | Value |
| --- | --- |
| `PUBLIC_URL` | `https://mehusercontent.com` |
| `ALLOWED_GITHUB_IDS` | `*` for everyone |
| `SENTRY_DSN` | The Sentry project that gets reports and [telemetry](#telemetry) |
| `ADMIN_SECRET`, `CRON_SECRET` | `openssl rand -hex 32` for each |
| `SERVER_SECRET`, `SERVER_SECRET_PREV` | Only for links from before sign-ins: what the server had until now |
| `SANDBOX_ORIGIN` | Optional. Also goes in `frame-src` in `vercel.json` |
| `CLOSED` | `1` stops publishing. Links stay, and can be taken down |

If the Vercel project exposes system environment variables, Sentry uses the commit as the release and Vercel's environment as the environment. Vercel only knows the commit if the project is connected to a Git repository. Otherwise, add `--env SENTRY_RELEASE=$(git rev-parse HEAD)` to `vercel deploy`.

3. Limit the rate of `/api/*` and `/b/*` in Vercel's firewall, and set a spend limit.

## Telemetry

With `SENTRY_DSN` set, the service sends Sentry its errors, traces, logs, a few metrics, and a check-in for each cleanup. Without it, nothing is sent and the SDK isn't loaded.

`src/telemetry.ts` defines an allowlist of fields and removes all others before sending. Requests are named by route, such as `GET /b/:token.bin`. Errors include the type, code and stack trace. The message is included only if it's one of meh's own or a known message that contains no data. Tokens, secrets, links, addresses, request contents and the requester's identity are never sent. The only exception is a report of a shared page, where the person reporting it chooses to send the link.

To send a new field, add it to the allowlist and add a test case to `test/telemetry.test.ts`, which checks the data that's actually sent. `src/telemetry.ts` is identical in `meh-identity` and `meh-public-artifacts`, so update both copies.

For an uptime check, use `/api/health`. It returns 503 if the service can't reach its database.

## On your own server

People sign in at `id.meh.tools` here too, and you list who may publish by GitHub account number: `gh api users/<name> --jq .id`.

```sh
docker build -t meh-public-artifacts .
docker run -d --name meh-public-artifacts --restart unless-stopped \
  -e PUBLIC_URL=https://artifacts.example.com \
  -e ALLOWED_GITHUB_IDS=1234567 \
  -e ADMIN_SECRET=$(openssl rand -hex 32) \
  -e CRON_SECRET=$(openssl rand -hex 32) \
  -v meh-artifacts-data:/data \
  -p 127.0.0.1:8788:8788 meh-public-artifacts
```

With `SENTRY_DSN` set too, a shared page has a **Report** button, and the server sends its [telemetry](#telemetry) to the same project. `SENTRY_ENVIRONMENT` and `SENTRY_RELEASE` are optional.

Call the cleanup once a day:

```sh
0 4 * * * curl -fsS -H "Authorization: Bearer $CRON_SECRET" http://127.0.0.1:8788/api/cron/cleanup >/dev/null
```

If your server is from before sign-ins, also keep its `SERVER_SECRET` for 30 days, or nobody can take down the links it has.

When `id.meh.tools` gets a new signing key, a server from before it answers that it has to be updated.
