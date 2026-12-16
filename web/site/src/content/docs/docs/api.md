---
title: The gateway's API
description: Everything an app can ask of a gateway, for writing your own client.
---

What the desktop app and the `meh` command use to talk to a gateway, and what your own
client can use too. [The gateway](/docs/gateway/) says what one is.

The types are in meh's source, in `crates/meh-link/src/api.rs` and `crates/meh-proto`. Where
this page and the types differ, the types are right. `crates/meh-client` is a complete client in
Rust.

A gateway understands apps one release older than itself. For that to work both ways:

- Ignore fields, events and news you don't know. New ones appear between releases.
- A `worker` is a computer that runs threads. Requests under `/link/` are for those, and aren't
  part of this API.

## The basics

- HTTPS with TLS 1.3 only, HTTP/1.1 or HTTP/2, usually on port 7433.
- The gateway signs its own certificate. Remember the certificate's SHA-256 when you pair,
  and accept only that one afterwards. No certificate authority is involved.
- Requests and replies are JSON. Bytes are standard base64.
- IDs are ULIDs: 26 characters, in order of time. You make up the IDs of the things you
  create, so sending a request again after a lost reply creates nothing twice.
- Times end in `_ms`: milliseconds since 1970.
- An error has a status of 400 or higher and `{"error": "a sentence to show as it is"}`.

| Status | Means |
| --- | --- |
| 400 | The request makes no sense, or the change was refused |
| 401 | The token is missing or has run out. Sign in again |
| 403 | This device isn't paired, or was removed. Pair again, as a new device |
| 404 | No such thread, or no such request in this release |
| 409 | The computer said no. `error` says why |
| 410 | The pairing code was used, or has run out |
| 421 | Another computer is the gateway now. `moved` says which |
| 503 | The thread's computer is offline, or the gateway is moving. Nothing is queued |

## Pairing

A device needs a code once. A code has 6 characters, works for 10 minutes, once, and allows
5 tries. Get one from the app under **Settings > Devices**, or with `meh code` on the gateway.

Make an Ed25519 key and a device ID first. **Make new ones every time you pair.** Removing
a device is for good, so an ID that was removed can never come back.

1. Start SPAKE2 (Ed25519 group, side A). The password is the code in capitals, and the
   identities are `meh device` and `meh gateway`. Send
   `POST /v1/pair/start` `{"message"}` and get `{"attempt", "message"}`.
2. Finish SPAKE2 with the reply's message. That gives the shared key.
3. Send `POST /v1/pair/finish` `{"attempt", "introduction", "confirmation"}`, where
   `introduction` is `{"id", "key", "name", "kind"}`. `kind` is `app`, `phone` or `computer`.
4. Get `{"welcome", "confirmation"}`, where `welcome` is `{"gateway", "key", "name"}`. Check
   the confirmation before you believe any of it.

A confirmation is an HMAC-SHA256. Its key is 32 bytes of HKDF-SHA256 over the shared key,
without a salt, with the info `meh pairing v1 device` for yours and `meh pairing v1 gateway`
for the gateway's. It covers these parts, each after its length as 8 big-endian bytes:

1. your SPAKE2 message, then the gateway's
2. the SHA-256 of the certificate you see
3. the introduction as JSON, without spaces, with the fields in the order above
4. for the gateway's, also the welcome in the same form

If somebody sits in between, the two sides see different certificates and this fails.

## Signing in

`POST /v1/challenge` gives `{"challenge"}`, good for a minute. Sign these bytes with your
device's key: `meh sign-in v1`, a zero byte, the gateway's ID, a zero byte, the challenge.
Send `POST /v1/token` `{"device", "challenge", "signature"}` and get
`{"token", "expires_in_ms"}`.

Send the token as `Authorization: Bearer …` with everything below. It lasts 10 minutes.

## Everything at a glance

`GET /v1/index` is one `Index`: the shared state, every thread's summary, what each computer
says about itself, and each profile's limits.

`GET /v1/news` streams the same as server-sent events, one JSON object in each. The first is
`{"news": "all", "index"}`. It can come again if you fall behind, and then it replaces
everything you had. After it:

| `news` | Has |
| --- | --- |
| `state` | `state`, `newest`: all of the shared state |
| `thread` | `thread`, `listed`: a thread is new or changed |
| `thread_gone` | `thread` |
| `worker` | `worker`, `info`: a computer came, went, or changed |
| `quota` | `profile`, `readings` |
| `alert` | `thread`, `why`, `text`: worth a notification. Only one app gets it |
| `moved` | `to`: another computer is the gateway now. It's the last news from this one |

## Threads

`POST /v1/threads` starts one:

```json
{
  "id": "01K…",
  "on": {"on": "tag", "tag": "gpu"},
  "project": "01K…",
  "profile": "01K…",
  "choice": {"model": "opus", "effort": "high"},
  "content": [{"type": "text", "text": "Fix the login page"}]
}
```

`on` is `{"on": "anywhere"}`, a tag, or `{"on": "computer", "id"}`. The gateway picks the
computer, or refuses and says why.

`GET /v1/threads/{thread}/log?after=0&limit=200` gives events in order. They're numbered
from 1 with no gaps, so ask again with `after` set to the last `seq` you have.

`GET /v1/threads/{thread}/events?after=0` streams them, and carries on as they happen:

| `type` | Means |
| --- | --- |
| `event` | `event`: the next one, in order, with none missing |
| `live` | `live`: text as it's written. It isn't kept: the whole message comes as an event |
| `caught_up` | You have everything so far |
| `offline` | The computer is offline. The stream stays open, and still has no gaps after |
| `gone` | The thread was deleted |

An event has `seq`, `at_ms`, `kind`, and that kind's fields. The kinds are in
`crates/meh-proto/src/event.rs`, and what messages are made of is in
`content.rs` next to it.

`GET /v1/threads/{thread}/blobs/{blob}` gives the bytes of anything too large for an event.
A blob never changes. Agents make them, so never trust one as a page of your own.

`POST /v1/threads/{thread}` does something, named by `do`:

| `do` | With | |
| --- | --- | --- |
| `send` | `content` | A message. If the agent is working, it gets it on the way |
| `interrupt` | | Stop this turn |
| `answer` | `question`, `answer` | Answer what it asked |
| `choose` | `choice` | Change model or effort, from the next turn |
| `rename` | `title` | |
| `dont_resume` | | Stay paused when the limit is over |
| `pin` | `pinned` | |
| `archive`, `restore` | | |
| `keep` | | Don't ask about archiving it for a week |
| `delete` | | For good, with its subthreads. Works while the computer is offline |
| `panels`, `panel` | `panel`, `action` | The side panel's tools |
| `app` | `seq`, `index`, `method`, `params` | A call from an MCP app in the conversation |
| `fetch` | `fetch` | Load something from a port on the thread's computer |

## Settings

`POST /v1/changes` takes a list of signed changes to the shared state: projects, profiles
and devices. Each is `{"change", "signature"}`. `change` is JSON **as a string**, because the
signature covers its exact bytes:

```json
{"stamp": {"ms": 1780000000000, "count": 0, "device": "01K…"}, "set": "project", "id": "01K…", "name": "web-app"}
```

Sign `meh change v1`, a zero byte, and the string. Every kind of change is an `Op` in
`crates/meh-link/src/shared.rs`.

The newest change to a thing wins, whatever order they arrive in. So your stamp has to be
newer than `newest` in the index: use the later of your clock and its `ms`, and if that's its
`ms`, a `count` one higher. More than 5 minutes ahead of the gateway's clock is refused.

`POST /v1/codes` `{}` makes a pairing code: `{"code", "expires_ms", "addresses"}`. With
`{"code"}` it accepts the code a new computer is showing.

`GET /v1/audit?limit=200` is who did what, newest first: `[{"at_ms", "device", "what"}]`.

## Computers

`POST /v1/workers/{worker}` asks a computer for something that isn't about a thread: which
repositories and accounts it has, an account's models, usage, a debug report, a sign-in, or
trying an API key. The gateway keeps a key that works, and lends it to the computers its
profile may run on, which hold it in memory. The requests are
`WorkerCommand` in `api.rs`.

`POST /v1/projects/{project}/secrets` `{"name", "value"}` sets a secret for one of the
project's MCP servers. The gateway keeps it the same way. An empty value forgets it. Nothing
gives keys or secrets back to an app.

`POST /v1/chatgpt` starts "Sign in with ChatGPT" for a Codex profile, and
`POST /v1/chatgpt/finish` ends it with what the browser came back with. The gateway keeps
the sign-in and renews it.

`POST /v1/gateway` `{"to"}` makes another computer the gateway. It answers when that's done,
with `{"gateway", "key", "name", "addresses", "certificate"}`. You get the same as `moved`
if you missed it. Go on there with the device ID and key you have, and accept only that
certificate. Before you ask, see if you can connect to it: the worker command `could_host`
says where it would be, and listens there for 20 seconds.

`GET /v1/terminals/{terminal}` streams a terminal's output as `{"at", "bytes"}`, where `at`
counts bytes from its start. Open it, then ask for what's there so far with the worker
command `terminal` and `{"action": "read"}`, and skip chunks from before that.
