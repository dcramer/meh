# meh-public-artifacts

A zero-auth, zero-database static artifact publishing host for [meh](https://meh.tools). Runs on Vercel + Vercel Blob, or self-hosted with Node 24 / Docker using a local directory.

Deploy this service on its own **separate registrable domain** (for example `mehusercontent.com`, never a subdomain of `meh.tools`) so published user HTML cannot share cookies, storage, or site isolation boundaries with any application domain.

## How it works

- `POST /api/publish` accepts a gzip-compressed standalone HTML bundle (up to 3.5 MB compressed / 8 MB uncompressed), writes `v1/<token>.bin` to Blob storage, and returns a secret share URL (`/s/<token>`) plus a stateless HMAC `manage_token`.
- `PUT /api/publish/<token>` updates an existing non-expired published artifact in place (verifying `Authorization: Bearer <manage_token>`) and resets its 30-day expiration.
- `DELETE /api/publish/<token>` deletes the blob immediately.
- `GET /s/<token>` serves a static viewer shell (`public/viewer.html`) with strict CSP that loads `public/sandbox.html` (its own HTTP CSP header with `sandbox allow-scripts allow-forms; connect-src 'none'; form-action 'none'`) and mounts the decompressed artifact inside an inner opaque-origin `srcdoc` frame.
- `GET /api/cron/cleanup` runs daily (`CRON_SECRET`) to batch-delete blobs older than 30 days.

## Deploy on Vercel

1. Create a Vercel project from this repository with **Root Directory** set to `meh-public-artifacts`.
2. Attach a **Vercel Blob** public store (`BLOB_READ_WRITE_TOKEN` is injected automatically).
3. Add Production environment variables:
   - `PUBLIC_URL=https://mehusercontent.com` (must be a separate registrable domain)
   - `SERVER_SECRET=<openssl rand -hex 32>` (mark sensitive; optional `SERVER_SECRET_PREV` during rotation)
   - `CRON_SECRET=<openssl rand -hex 32>` (mark sensitive; required for daily 30-day cleanup)
   - `BLOB_PUBLIC_BASE_URL=https://<store-id>.public.blob.vercel-storage.com` (recommended — lets `viewer.js` fetch blobs directly from Vercel Blob without hitting `/api/b/:token`)
   - `CLOSED=1` (emergency kill switch for writes)
   - If you configure a custom `SANDBOX_ORIGIN` or custom `BLOB_PUBLIC_BASE_URL` host, update `frame-src` / `connect-src` in `vercel.json` to include it.
4. Configure Vercel Firewall (WAF) rate limiting on `/api/publish*` (`POST`, `PUT`, `DELETE`).
5. Set a Vercel Spend Limit as a billing backstop.

## Self-host with Docker

```sh
docker build -t meh-public-artifacts .
docker run -d --name meh-public-artifacts --restart unless-stopped \
  -e PUBLIC_URL=https://artifacts.example.com \
  -e SERVER_SECRET=$(openssl rand -hex 32) \
  -e CRON_SECRET=$(openssl rand -hex 32) \
  -v meh-artifacts-data:/data \
  -p 127.0.0.1:8788:8788 meh-public-artifacts
```

Schedule a daily cron job to prune expired blobs on disk:

```sh
0 4 * * * curl -fsS -H "Authorization: Bearer $CRON_SECRET" http://127.0.0.1:8788/api/cron/cleanup >/dev/null
```
