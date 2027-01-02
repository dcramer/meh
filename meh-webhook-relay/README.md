# meh-webhook-relay

Passes webhooks on to gateways of [meh](https://meh.tools) that nothing on the internet can reach. A gateway opens a connection and gets an address for each key it sends. What arrives there goes down the connection, and the gateway's answer goes back to the sender.

The relay doesn't know what a webhook is about. It passes on the method, query, headers and body, and the gateway checks the signature. A body of a `GET` or `HEAD` is left out, and the query is written as a URL parser writes it.

## How it works

- `POST /v1/connect` takes `{"keys": […]}`: up to 200 random keys of 32 bytes, as base64url. An address is the SHA-256 of its key, so only who has the key can receive there. The response streams one JSON object per line: `ready` with the URLs in the order of the keys, then each `delivery`, and a `ping` every 20 seconds. A client ignores types and fields it doesn't know, since more can be added.
- `/v1/hooks/<address>` takes a webhook with any method, and waits up to 4 seconds for the gateway's answer.
- `POST /v1/answers/<delivery>` is that answer: a status, and optionally a body of up to 64 KB as JSON or plain text. It can have `Content-Type`, `Retry-After`, and headers for a handshake that start with `X-Hook-`, `Hook-` or `WebHook-`. If several connections answer, the first one counts.
- A connection lasts 13 minutes, or as long as its access token. 30 seconds before the end it says `reconnect`. The gateway then opens the next one before this one closes, so nothing is missed. It may get a delivery twice, with the same `id`. An account that opens a seventh connection loses its oldest, which says `replaced` first.
- A webhook is kept only until it's passed on. If no gateway is connected, none answers, or it's too slow to take a webhook, the sender gets a `503` with `Retry-After`, and has to send it again.
- Connecting and answering need an access token of [`id.meh.tools`](../meh-identity/README.md), signed with ML-DSA-65. `access_token.ts` and `identity_issuer.ts` in `meh-webhook-relay/src` are the same as in `meh-public-artifacts/src`, and a test compares them.

`wire.json` has an example of every message, and the status of every refusal, which is `{"code", "error"}`. The tests here use it, and so should those of any client.

| Limit | |
| --- | --- |
| Body of a webhook | 1 MB, or `MAX_BODY_BYTES` up to 4 MB |
| Headers and query of a webhook | 16 KB, without those that belong to the connection or the host |
| Webhooks | 300 a minute for each address |
| Connections | 6 at once and 20 new ones a minute for each account |

## What others can see

Instances pass messages to each other through Postgres. Messages are encrypted with AES-256-GCM, and topics are hashed, so the database sees neither webhooks nor addresses. `NOTIFY` only says that there is a message. It's deleted once it's read, and what nobody read expires after seconds and is deleted within a minute while an instance runs, or else by the daily cleanup. Its table is `UNLOGGED`, so messages aren't in the write-ahead log, and a crash of the database empties it. Only suspended accounts are kept for good.

The relay logs no addresses, headers or bodies. The host may log the path of a request, which has the address in it. An address only lets someone send.

## Suspend an account

```sh
curl -fsS https://hooks.example.com/admin/suspend -H "Authorization: Bearer $ADMIN_SECRET" -d '{"account": "<id>", "github_id": 1234567}'
```

One of the two is enough. It closes the account's connections right away, or within a minute if the instances couldn't be told. `/admin/unsuspend` takes the same.

## Deploy on Vercel

1. Create a project with the root directory `meh-webhook-relay`. It needs a plan that lets a function run for 800 seconds.
2. Attach a Neon Postgres database in the region of the functions. It sets `DATABASE_URL` and `DATABASE_URL_UNPOOLED`. The tables are made at the first start.
3. Set these variables:

| Variable | Value |
| --- | --- |
| `PUBLIC_URL` | Where the relay is, such as `https://hooks.example.com` |
| `ALLOWED_GITHUB_IDS` | `*` for everyone |
| `DATABASE_URL` | The pooled address of the database |
| `DATABASE_URL_UNPOOLED` | Its direct address, for `LISTEN`. The relay doesn't start if notifications don't arrive on it, such as through a pooler. Optional if `DATABASE_URL` is direct |
| `ENCRYPTION_SECRET` | `openssl rand -hex 32`. Changing it lifts every suspension |
| `ADMIN_SECRET`, `CRON_SECRET` | `openssl rand -hex 32` for each |
| `MAX_BODY_BYTES` | Optional |

4. Vercel calls `/cron/cleanup` once a day with `CRON_SECRET`, to delete what instances left behind. Running instances do the same every minute.
5. Limit the rate of `/v1/*` in Vercel's firewall, and set a spend limit.

`GET /v1/health` checks the database and the connection that listens. Each instance keeps one direct connection and up to 5 pooled ones. While an instance runs, it renews itself every 10 seconds, so the database doesn't scale to zero. If an instance crashes, senders to its gateways get their `503` only after 4 seconds, for up to 30 seconds.

## On your own server

One container needs no database. People sign in at `id.meh.tools` here too, and you list who may connect by GitHub account number: `gh api users/<name> --jq .id`.

```sh
docker build -t meh-webhook-relay .
docker run -d --name meh-webhook-relay --restart unless-stopped \
  -e PUBLIC_URL=https://hooks.example.com \
  -e ALLOWED_GITHUB_IDS=1234567 \
  -e ADMIN_SECRET=$(openssl rand -hex 32) \
  -p 127.0.0.1:8789:8789 meh-webhook-relay
```

Put a proxy with HTTPS in front that doesn't buffer responses or close quiet ones within 30 seconds. Without a database, a suspended account is only kept until a restart, so take it off `ALLOWED_GITHUB_IDS` too. For more than one container, set `DATABASE_URL` and `ENCRYPTION_SECRET`, and `DATABASE_URL_UNPOOLED` too if the first goes through a pooler.

To run the tests of the message bus against a real Postgres, set `TEST_DATABASE_URL`.
