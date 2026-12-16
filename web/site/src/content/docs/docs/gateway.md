---
title: Gateway
description: The one part of meh that listens. What it's responsible for, what it keeps, and how it passes things between apps and workers.
---

The gateway is the only part of meh that listens for connections. Apps and [workers](/docs/worker/)
connect to it, and never to each other. It decides who gets in, keeps what they share, and passes
everything between them.

There's exactly one. It isn't a separate program but a role of mehd, so the computer it's on is
also a worker.

## What it's responsible for

| It does | It doesn't |
| --- | --- |
| Let devices in, and cut them off | Run agents. That's the worker in the same mehd |
| Keep projects, profiles and devices | Keep conversations. It asks the worker that has them |
| Keep a list of all threads and their states | Decide what happens in a thread, or in which order |
| Pick the worker for a new thread | Move a thread to another worker |
| Pass orders to workers, and their reports to apps | Hold messages for a worker that's away |
| Keep API keys and secrets, and lend them out | Give a key back to an app |

## How it works

### Two kinds of connection

**Apps** use the [public API](/docs/api/). They send requests, and keep two streams open: one with
news about all threads, and one with everything that happens in the thread on screen.

**Workers** each keep one connection open and get their orders through it. They send reports back:
that something happened in a thread, that a limit moved, or the answer to an order. A worker says
something at least every 15 seconds. After 45 seconds of silence, the gateway counts it as offline.

The worker on the gateway's own computer gets the same orders and sends the same reports, only
without a network in between. So there's one way for things to work, not two.

### Who gets in

A device is its key. App or worker, it makes an Ed25519 key and shows it to the gateway once, with a
pairing code that lasts 10 minutes. The code proves both sides to each other, even with somebody
listening in between. The device also remembers the gateway's certificate and accepts no other.

After that, a device signs in with its key and gets a token for 10 minutes at a time. Removing a
device ends its connections at once and is final. It can only come back as a new device.

### What's shared

Projects, profiles and devices are the shared state. It's a set of small facts, such as "the name of
this project". An app changes one by sending a new value, signed with its key. For each fact the
newest change wins, whatever order they arrive in.

Every worker gets the whole shared state when it connects, and again whenever it changes. So a
worker always knows the project's settings without asking.

### The list of threads

For each thread the gateway keeps a summary: its title, which worker has it, whether it's running or
waiting for you, its pull request, and what it has used. Workers send a new one whenever something
changes. That's what the sidebar shows, and why threads on a computer that's off are still in it.

The conversation itself isn't there. When an app opens a thread, the gateway asks the worker for the
events, and tells it to send new ones as they happen until nobody has the thread open any more.

### Picking a worker

A new thread asks for a computer, a tag, or anywhere. The gateway goes through the workers that fit
and drops the ones that:

1. may not run this profile, because it's limited to a tag or the computer is reserved
2. don't have the project and can't clone it
3. are offline, or aren't signed in to this profile

If none are left, it refuses and says why. Otherwise it prefers a worker that already has a
checkout, and then the one with the fewest running threads. The worker checks the first rule again
for itself.

### Passing things on

An order goes to a worker that's connected, or it's refused right away with "atlas is offline".
Nothing waits in a queue, so a message can't surprise you hours later. The one exception is deleting
a thread, which is remembered until its worker is back.

News that's worth a notification goes to one app only: the one you used last, of those that are open.

### Keys and secrets

API keys, the secrets of MCP servers and "Sign in with ChatGPT" live on the gateway. It lends each
worker only what it has a use for: keys of profiles that may run there, and secrets of projects it
can have. Workers hold them in memory.

A ChatGPT sign-in is never lent itself. The gateway renews it, and hands out tokens that last an
hour. Claude's and GitHub's sign-ins aren't here at all. They stay on each worker.

### Moving to another computer

The role can move, and the old gateway alone decides whether it has. It checks that it can reach the
new one, stops accepting changes, hands over everything it keeps, and waits until the new one
answers. Only then does it step down. A failure before that changes nothing.

Threads stay on their workers. Apps and workers follow by themselves, and the old gateway points
the way for 30 days to those that were off.

## When it's off

Workers carry on with what they were doing, but no app can see or answer any thread. Workers try to
connect again, at least every 30 seconds. Once they do, they send every thread's summary, so nothing
is missed.

If the computer is lost for good, so are the settings and keys on it. Conversations and worktrees
are still on the workers.

## What it keeps on disk

| In `~/.meh` | |
| --- | --- |
| `gateway.db` | The shared state, the list of threads, and the last 50,000 lines of who did what |
| `secrets.json` | Keys, secrets and ChatGPT sign-ins. Only your user can read it |

It listens on port 7433, on the local network, [Tailscale](https://tailscale.com) and the computer
itself. It never uses a public address unless you name one.

## Setting it up

Choose a computer that stays on. The app makes one the gateway when you first open it, or run this
there:

```sh
meh gateway    # become the gateway
meh code       # a link to connect one more app
meh audit      # what each device did
```

For a VPN other than Tailscale, name the address to listen on: `meh gateway --listen 10.8.0.2`.

To move it, open **Settings > Devices**, and under the other computer's **⋯** choose **Make it the
gateway…** Neither of the two may be running a thread.
