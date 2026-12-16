---
title: The gateway
description: The one computer your apps connect to. How to choose it, reach it and move it, and how it works.
---

The gateway is the one computer that your apps connect to. It passes messages between them and the
computers that run your threads, and keeps what they share, such as settings and sign-ins.

It's a role, not a machine you have to buy. If you have one computer, that's your gateway, and it
runs your threads as well.

## Use it

### Choose one

Choose a computer that stays on. While the gateway is off or asleep, no app can reach any thread,
even one on another computer. A desktop, a home server or a cloud machine all work. A laptop is
fine while it's your only computer.

The first time you open meh, it asks **Where should your agents run?** What you choose becomes your
gateway:

- **This computer**, or **This Mac**, sets it up right there. On Windows you choose a WSL system
  instead.
- **Another computer** gives you a command. Run it on that computer, then paste the link it prints
  into meh.

If mehd is on the computer already, you can also start there:

```sh
meh gateway
```

It prints a link to paste into the app.

### Connect another app

1. Open **Settings > Devices**. Next to **Add another app**, choose **Show a link**.
2. Open meh on the other device, choose **I already have a gateway**, and paste the link.

A link works once, for 10 minutes. If no app is at hand, run `meh code` on the gateway to get one.

To add a computer that runs threads, use **Add a computer** on the same page instead.

### Reach it from anywhere

The gateway listens on your local network and on [Tailscale](https://tailscale.com). With Tailscale
on both devices, the app works wherever you are, with nothing to set up in meh.

For another VPN, say which address to listen on. This takes the place of the local network and
Tailscale, so repeat `--listen` for each address you want:

```sh
meh gateway --listen 10.8.0.2
```

This starts mehd again, which stops any thread that's working on that computer.

If a new computer can't reach the gateway at all, your app can carry its connection over SSH. While
you add the computer, choose **It can't, so connect it through SSH**. It stays connected as long as
the app is open and its computer is awake.

### Move it to another computer

1. Open **Settings > Devices**.
2. Under the computer that should take over, open **⋯** and choose **Make it the gateway…**

Your apps and computers follow by themselves, and threads stay where they are. Before you start:

- Both computers have to be on, and neither may be running a thread.
- Your app and the old gateway have to be able to reach the new one.
- The new one can't run an older meh than the old one.

A device that was away for the move finds the new gateway through the old one, for 30 days. After
that, add it again.

### See who did what

```sh
meh audit
```

On the gateway, this lists what each of your devices did, with the newest last. It leaves out
requests that only look at something.

## How it works

### Only the gateway listens

Your apps and your other computers connect to the gateway, never the other way round. So a computer
behind a router, in the cloud or in WSL needs no open port. It only has to reach the gateway.

Each computer keeps one connection open. Messages for its threads come in over it, and everything
that happens in them goes out. Terminals, files and previews take the same way.

### What's kept where

| Where | What |
| --- | --- |
| The gateway | Projects, profiles and devices. The list of threads, with their titles and states. API keys, secrets of MCP servers, and "Sign in with ChatGPT" |
| The computer that runs a thread | The whole conversation, the worktree and its branch. Claude's, Codex's and GitHub's own sign-ins |
| The app | Messages you haven't sent yet, and how its window is laid out |

The gateway lends keys and secrets to the computers that need them, which hold them in memory. On
the gateway they're in a file that only your user can read. Apps can set a key but never read it
back.

### Who gets in

A device needs a link or a code once. That's when the two exchange keys, and from then on each
recognises the other. Everything between them is encrypted, and somebody in the middle can't pass
for either. [The gateway's API](/docs/api/#pairing) has the details.

Removing a device under **Settings > Devices** cuts it off right away, for good. To let it back in,
add it again.

### When something is off

| What's off | What happens |
| --- | --- |
| The gateway | Threads on other computers carry on, but you can't follow or answer them. Computers keep trying to connect, at least every 30 seconds, and nothing they did meanwhile is lost |
| A computer | Its threads stay in the sidebar, but their conversations are on it, so they open when it's back. A message to it is refused and stays in the box. It's never sent later by surprise |
| Your app | Nothing. Threads carry on, and the app catches up when you open it |

A thread that uses "Sign in with ChatGPT" is the exception. Its computer has to reach the gateway
about once an hour, or the sign-in it borrowed runs out.

### How a move works

The old gateway decides, alone. It first checks that it can reach the new one. Then it stops
accepting changes, hands over everything it keeps, and waits until the new one works. Only then does
it step down. If anything fails before that, it carries on as the gateway and nothing has changed.

This needs the old gateway to be working. If it's lost, the settings and sign-ins on it are lost
too, and you set up a new one. The worktrees and branches are still on the computers that ran the
threads.

## Good to know

| | |
| --- | --- |
| Port | 7433. After a move, the next free one up to 7442 |
| Addresses | Local network, Tailscale and the computer itself. Never a public address, unless you name one with `--listen` |
| Links and codes | Work once, for 10 minutes. A code allows 5 tries |
| A computer counts as offline | When it hasn't been heard from for 45 seconds |
| `meh audit` | Keeps the last 50,000 lines, and shows 50 unless you add `--limit` |
| Its files | `gateway.db` and `secrets.json`, in `~/.meh` |
| How many | One. A second one that takes over by itself isn't built yet |
