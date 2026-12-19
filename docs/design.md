# Meh design notes

> The design meh was built from, as it stood on 14 December 2026, before there was any code. The
> numbered rules, such as **GW5**, are what comments in the code refer to.
>
> This is a record, not a description. [What changed when it was built](#what-changed-when-it-was-built)
> says where the program does something else. The
> [overview](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH) that came after is shorter and
> has other numbers. The mocks and drawings aren't here.

meh, short for **me**ta-**h**arness. A small, private, open-source app for running your coding
agents across your own devices.

## In one minute

meh, short for meta-harness, is a small, fast, open-source app for running the coding agents
you already use (Claude Code, Codex and Pi) on your own devices. You work in **projects** and
**threads**. Each thread starts from a **profile** (an agent plus the account it signs in with)
and works in its own git worktree, and agents never ask for permission. A small service, mehd,
runs on each computer that runs agents. One of them is also a gateway: the only kind of thing
your desktop and phone apps connect to, over HTTPS on your local network (Tailscale works too).

### Words

- **Device:** anything paired. Computers and apps.
- **Computer:** a machine running mehd. It runs agents, which makes it a **worker**; it can
  also be a **gateway**.
- **Gateway:** the only thing that listens. Apps and workers connect to it. People see this
  word in the app too.
- **App:** the desktop or phone app, or the meh CLI. Apps show and send; computers hold
  everything.
- **Tag:** a word on a computer, automatic (linux, gpu) or yours (work). A thread can run on a
  computer, a tag, or anywhere; a profile can be limited to a tag, and a computer reserved for
  such profiles.
- **Project, thread, profile:** a repo; one conversation with one agent in its own worktree; an
  account for one agent.

### Decided so far

- **1** Projects, threads and profiles are the only things you manage. Projects choose which
  accounts they use. Devices show up only as where a thread runs.
- **2** Auto-approve only, and every thread works in its own git worktree. There's no sandbox
  at first: an agent can do what your user can on that computer. Sandboxing comes later,
  starting with the agents' own.
- **3** mehd runs on macOS and Linux. Windows gets the desktop app; WSL is simply Linux to meh,
  with no special handling.
- **4** One adapter per agent, and one gateway that every app talks to over HTTPS.
- **5** A native Rust shell (GPUI, pending a two-day test) around one system web view for the
  conversation, so MCP apps are ordinary sandboxed iframes.
- **6** Plugins are how meh is built: the side-panel tools sit on the same API plugins will
  use. Third-party plugins come later.
- **7** The app reopens on your last thread, and new threads start from a composer, not a
  dialog.
- **8** A profile is a harness plus an account, named for you, not a computer. Its settings
  live in the gateways' shared state, and each computer signs in once. meh installs the agents
  itself, at versions it has tested. Claude Code and Codex first; Pi later.
- **9** Gateways are the only things that listen: meh's API and its authority. Workers dial out
  to them and own their threads; apps talk only to a gateway. Several equal gateways can share
  state as a CRDT; one is the normal case. The local network for now, with Tailscale working
  the same way; a public address later changes gateways only.
- **10** A thread runs on a computer, a tag or anywhere, chosen with one chip; each project has
  a default. Profiles can be limited to a tag and computers reserved, so work stays on work
  machines. Agents use the same choice when they start subthreads.

Early draft. Two high risks need answers first: the Claude subscription rules, and whether a
web-view conversation inside a native shell feels native. See Risks and Order of work.

### Open decisions

- **?** **Sandbox:** when, and whether the agents' own sandboxes are enough (Sandbox).
- **?** **Handoff** of a started thread to another profile or computer.
- **?** **iOS notifications:** a small relay that sends content-free pings, or no instant push
  on iOS (Risks).
- **?** **A second gateway:** designed in, built when someone needs it.
- **?** **Claude subscriptions** through the Agent SDK: what the terms allow (Risks).

## Why meh, and when not

Orca and T3 Code are good, open-source (MIT) tools that already do much of this. meh isn't
trying to beat them; it makes different trade-offs. If those trade-offs don't matter to you,
use one of them today.

|  | meh | Orca | T3 Code |
| --- | --- | --- | --- |
| Core idea | A small, quiet supervisor for threads | An IDE for a fleet of parallel agents | A control surface for the agents on your devices |
| Drives agents through | Structured adapters, terminal as fallback | The terminal: any CLI agent | Structured providers (app-server, SDKs, ACP) |
| Built with | Rust daemon; native shell around a web-view conversation | Electron and TypeScript | Node server; Electron, web and React Native apps |
| Remote devices | mehd on each computer, one of them the gateway; Tailscale or LAN | SSH worktrees, or a headless Orca server | A t3 server per device: LAN, Tailscale, SSH, or the T3 Connect service |
| Phone | Planned, not built | iOS and Android companion | iOS, Android and web apps |
| Safety model | Auto-approve and a worktree per thread; sandboxing later | Each agent keeps its own permission settings; sandboxes come from community plugins | Permission modes; the default, Full access, runs with no sandbox. Supervised asks and uses the agent's sandbox |
| Scope | Deliberately small | Broad: design mode, browser, Linear, diff annotation | Broad: previews, checkpoints, workflows, multi-repo |
| Maturity | A design doc | Shipping, with releases most days | Shipping, with a stable orchestrator |

### Choose Orca if

- **+** **You live in terminals.** Every agent runs as itself, so anything with a CLI works on
  day one, including ones nobody has written an adapter for.
- **+** **You want breadth now:** embedded browser and design mode, GitHub and Linear tasks,
  line comments on diffs, SSH worktrees, a phone app, account switching with usage.
- **−** **Trade-offs for our goals:** Electron costs memory, and a headless Orca server still
  needs Electron's libraries and a virtual display on Linux. The feature list is long, which is
  exactly the complexity meh is reacting to. A terminal view also gives less structure to read,
  archive or summarize.

### Choose T3 Code if

- **+** **You want meh's architecture today.** T3 Code is the closest thing: a server on each
  device, with desktop, web and phone apps as views of it, structured providers, multiple
  accounts, and an MCP that lets agents create and message threads.
- **+** **You want easy remote access,** including the optional T3 Connect service that links
  devices without setting up a network.
- **−** **Trade-offs for our goals:** a Node server and an Electron desktop app are heavier
  than a Rust daemon and a native shell around the system web view. Optional cloud linking is
  convenient, but meh's stance is no service of its own at all.

### Choose meh if

- **+** **Small and native matters:** a Rust daemon and a native shell using the system web
  view (no bundled browser), with near-zero overhead on top of the agents. Still to be proven
  by the UI test.
- **+** **Fewer concepts:** projects, threads and profiles. Everything else stays out of sight.
- **+** **No prompts:** every thread in its own worktree, and one HTTPS gateway as the only
  thing that listens.
- **+** **Fully private:** your computers, Tailscale and your local network. The one possible
  exception is a content-free push relay for iOS.
- **−** **Trade-offs:** nothing exists yet. Fewer agents and features at first, no phone app at
  launch, and no relay means phone notifications are harder.

If the spikes show these differences don't hold up, contributing to one of them beats building
another app.

## What it must do

The what, not the how. IDs are for reviews.

### Principles

- **P1** **Three ideas:** projects, threads (which can have subthreads) and profiles. Devices
  show up only as where a thread runs; worktrees and sandboxes stay out of sight.
- **P2** **Minimal, with clean typography.** The conversation is the main view. Diffs, terminal
  and preview live in a side panel.
- **P3** **Fast and light.** meh adds almost nothing on top of the agents it runs, and starts
  instantly.
- **P4** **Open and private.** Open source. No account, no tracking, no meh servers. Your data
  stays on your devices.
- **P5** **Simple beats complete.** Every new feature or concept has to earn its place.
- **P6** **Hide the machinery.** People see projects, threads, profiles and their computers.
  Workers, codes, certificates and sync stay under the hood; the one technical word people meet
  is "gateway", the computer everything connects to.

### Where it runs

- **PL1** **Desktop app** on macOS, Windows and Linux, from one codebase.
- **PL2** **Phone app** for iOS and Android, later, with the same protocol and the same
  conversation view.
- **A1** **Computers and phones.** Computers run mehd and can run agents; one of them is also
  the gateway every app connects to. Phones and desktops are apps. Every device pairs once.
- **A2** **mehd runs the agents,** on macOS or Linux. WSL counts as Linux.
- **A3** **Reachable privately** over Tailscale or the local network. Nothing is exposed to the
  public internet.
- **A4** **Close the app anytime.** Threads keep running, and reopening shows where they are.
- **A5** **Several devices at once** can watch and drive the same thread.

### Running agents

- **M1** **Uses the agents you have.** Claude Code and Codex first, Pi next; others through ACP
  or a plain terminal.
- **M2** **Talks to each agent the best way it allows,** with a plain terminal as the fallback.
- **M3** **Gives agents extra tools:** ask you, notify you, start or message another thread,
  show something. Over MCP and as a meh CLI; the list is under Architecture.
- **M4** **Uses each agent's own sign-in.** meh never sees subscription credentials. API keys
  are stored only on the computer that uses them.
- **M5** **Profiles.** A profile is a harness plus the account it signs in with, identified the
  way the agent reports it: an email, or for API keys the organization and the key's last
  characters. That pair is what's stored. It's named for you ("Claude", or "Claude (client.co)"
  once there's a second Claude account) and can be renamed, like "Work Claude" in the mocks. It
  carries a default model and effort, and isn't tied to a computer; each computer signs in
  once. Each project has a default profile and a list of allowed ones, so with many accounts
  you choose once per project.

### Projects and threads

- **W1** **A project is usually a git repo,** with a checkout on one or more computers. Each
  thread runs on one of them.
- **W2** **Every thread gets its own git worktree.** No other mode.
- **W3** **Subthreads for sub-agents,** nested under their thread. See Threads.
- **W4** **Finished threads archive themselves,** by clear rules, always undoable. See Threads.
- **W5** **Finish from the app:** open a PR, merge, or throw it away. meh cleans up.

### Extensibility

- **X1** **Plugins are the way meh grows.** The side-panel tools (Changes, Terminal, Preview,
  Files, Usage, Info) are built on the plugin API, not special cases. Third-party plugins come
  later, once that API has settled.
- **X2** **Small core.** The core does threads, profiles, adapters, sandboxing, the gateway and
  drawing. Everything a team might want to change is a plugin.
- **X3** **Plugins work everywhere.** A plugin written once shows up on desktop and phone, for
  threads on any computer.
- **X4** **Plugins are safe to try.** Each one says what it needs, and project plugins only
  load once you trust the project.

### Safety

- **S1** **Agents never ask for permission.** Everything is auto-approved.
- **S2** **Worktrees keep threads apart.** Each thread changes only its own worktree's branch.
  With no sandbox, an agent can still do anything your user can on that computer, so meh says
  so plainly at setup.
- **S3** **Sandboxing later, and optional at first:** agents walled into their folder, kept
  away from secrets like SSH keys, and limited to allowed hosts. The Info panel always says
  whether a thread has one.
- **S4** **The connection is secure by design:** HTTPS to a gateway that listens only on
  Tailscale or the local network. See Security.

### Inline apps and GitHub

- **U1** **MCP Apps in the conversation,** each in an isolated frame, and openable in the side
  panel or full window.
- **G1** **Live pull request status:** checks, reviews, merge state.
- **G2** **Checks GitHub once per repo,** not once per window or device.
- **G3** **Review, approve and merge** without leaving meh.

## Getting started

Install the app, pick where agents run, go. On your own computer there's nothing to type; on
another one, a single pasted command.

### The first run

- **1** **Install the app.** A download for macOS, Windows or Linux, or Homebrew, winget and
  Flathub.
- **2** **Choose where agents run** (mock below). This computer: the app sets up mehd here as
  your gateway, on a Mac or Linux. On Windows this option isn't offered; a WSL install counts
  as another computer. Another computer, better if one stays on: the app shows curl -fsSL
  https://meh.tools/install | sh -s -- --gateway --code K7Q4M2. Run it there and paste the link
  it prints into the app. The two need to reach each other, on the same network or a VPN like
  Tailscale.
- **3** **Connected.** meh installs the agents (ON8) and makes a profile for every account it
  finds signed in, named for you; rename them in Settings anytime. Nothing else is asked now:
  other agents and GitHub ask to sign in the first time they're needed. Only "no agent signed
  in at all" stops here, with one Sign in button. A one-time note says agents there can do what
  your user can.
- **4** **Add a project:** a folder on that computer, or clone a GitHub repo there.
- **5** **Go.** A new thread opens in that project.

A phone is added from Settings, Devices: scan the QR with the phone app.

First run

Choose, copy one command, paste one link, go. Choosing This Mac skips steps 2 and 3. Profiles
are named for you and renamed in Settings; sign-ins are asked for when they're first needed.

### Adding a computer

A new computer joins as a worker. It dials your gateway, so it never has to be reachable
itself.

#### The flow

- **1** **In the app, Add a computer** (from the "where" chip, Settings or ⌘K). It shows one
  command with your gateway's address and a one-time code filled in.
- **2** **Run it on the new computer,** in any terminal: curl -fsSL https://meh.tools/install |
  sh -s -- --join 'https://192.168.1.24:7433/#K7Q4M2'. It installs the signed release as a service for
  your user, dials the gateway, and proves the code through SPAKE2, so nobody watching learns
  it. Sudo is asked only if the system needs it.
- **3** **It joins by itself.** The app moves on: the worker installs the agents (ON8) and
  matches sign-ins to your profiles (PF3). Anything missing, like an agent sign-in or GitHub,
  is asked for the first time it's needed there.
- **4** **Back where you were,** with the new computer chosen.

Changed since: Add device takes a name first. The app runs ssh, shows what it asks, sends the
mehd it carries and joins the device by itself. The command is for devices without SSH. A link in
the same box switches the app to that gateway, after asking.

#### Other paths

- **AD1** **The first computer** gets --gateway instead of --join. It becomes the gateway and
  prints a link to paste into the app.
- **AD2** **It can't reach the gateway:** the install says so. Put both on a network or VPN
  that connects them (Tailscale works), or let the desktop app carry its link over ssh -R while
  that computer is awake (GW22). When the app switches gateways, such a link stays with the
  gateway it was made for.
- **AD3** **The code expired or was used:** Add a computer shows a fresh command. A computer
  installed by hand, with no code, runs meh setup join atlas and prints a code to enter in the app
  instead.
- **AD4** **Already joined to another gateway:** meh setup reset on that computer clears it.
- **AD5** **Different versions:** the gateway brings a worker that's behind up to its own
  version when it connects (ON6).
- **AD6** **Windows:** the desktop app runs natively; mehd doesn't. To run agents on a Windows
  PC, run the same command inside WSL, which is Linux to meh. Workers only dial out, so WSL's
  networking needs nothing.
- **AD7** **Phones** scan a QR from Settings, Devices: the gateway's address and a one-time
  code. Away from home they need Tailscale to reach it.

Adding a computer or a phone

Copy, run, back to work. Step 6 is what happens when the new computer can't reach atlas.

### Installing mehd

- **ON1** **One file.** mehd is a single binary per system and chip. Anything an adapter needs
  beyond that (Node for the Claude Agent SDK) goes in mehd's own folder, never system-wide.
- **ON2** **Three ways in.** The desktop app installs on its own computer itself. Anywhere
  else, the command from the app: curl -fsSL https://meh.tools/install | sh -s -- with
  --gateway or --join, which checks the release signature. Homebrew, apt and dnf repositories
  and signed downloads install the same binary; then meh setup gateway or meh setup join finishes the job.
  (The domain is a placeholder.)
- **ON3** **Your user, not root.** A launch agent on macOS; a systemd user service on Linux,
  set to keep running after you log out without sudo where the system allows it, and with one
  sudo prompt where it doesn't. System packages are never installed silently; meh shows the
  exact command.
- **ON4** **WSL is just Linux.** meh ships nothing special for it. WSL stops when idle, so a
  WSL worker goes offline unless you keep it running; the docs show the setting.
- **ON5** **Pairing.** The command the app shows carries a one-time code, good for 10 minutes,
  so nothing is copied back. A computer installed without one prints a code to type into the
  app instead.
- **ON6** **Updates.** Gateways update themselves in the background and bring workers to their
  version when they connect. A worker updates between turns, never during one, and is made to
  after a day. Every link tolerates one version of difference, so nothing breaks while machines
  catch up. Apps further behind are told to update.
- **ON7** **Clean removal.** meh setup uninstall stops the service and removes the binary, then asks
  separately about threads, worktrees and the search index.
- **ON8** **Agents come with meh.** mehd installs them into its own folder: Claude Code inside
  the Agent SDK package, Codex as its release binary, Pi as an npm package on mehd's Node. Each
  mehd release pins the versions it was tested with, with checksums, and checks every download
  against them. The agents' own updaters are turned off; agents update with mehd. An agent you
  installed yourself is ignored unless you point that computer at it, and meh warns if its
  version is out of range. Existing logins still work, because they live in the agent's
  settings folder, not its binary.
- **ON9** **When something's wrong:** meh doctor on any computer checks the service, the
  gateway link, agents, sign-ins and git, and says what to do. Logs live in one place per
  computer, and the app can copy a debug report covering every computer, with secrets removed.

## How it behaves

Product rules, in the order you meet them.

### Threads and subthreads

- **H1** **A thread is one conversation with one agent,** in its own worktree, with at most one
  pull request.
- **H2** **A subthread is a thread started by another thread.** The agent's own helpers (like
  Claude Code's sub-agents) are shown read-only and work in the parent's folder. Threads
  started through meh's tools are full threads, each in its own worktree branched from the
  parent's branch, on the parent's computer unless it asks for another (WR7).
- **H3** **Flat where it can be.** Project names are section labels. Threads sit directly under
  them, not indented. Subthreads indent one step with a guide line and collapse when they
  finish. Deeper levels are listed under their top-level thread rather than indenting further.
- **H4** **What's going on comes first.** A Now group at the top holds every thread that needs
  you, then failed ones, then running ones, from every project. Each has a line under its title:
  the question, what went wrong, or the last thing the agent said. The rest stay under their
  project, and a thread goes back there when it's quiet again. A subthread brings its family
  along. Status shows on the thread row, never on the project.
- **H5** **Pinned threads come next,** in a Pinned group above every project, with their
  project named beside them. A pinned thread is in Now while something's going on, then goes
  back. Pin from the row menu or by dragging. Pinned threads never archive on their own (R5).
- **H6** **Row actions on hover.** A ⋯ button replaces the row's detail; the same menu opens on
  right-click: Pin, Rename, Copy link, Open in new window, Archive, and Delete, which asks
  first.

### Getting around

- **NV1** **Reopen where you left off.** The app opens on the last thread you had open on that
  device, at the same scroll position, with the panel as you left it. ⌘[ and ⌘] go back and
  forward between threads.
- **NV2** **The sidebar is a toggle.** ⌘\ or the button at its top hides it, and each
  window remembers. The button is at the start of the thread's header while it's hidden.
- **NV3** **Hidden, not missed.** With the sidebar hidden, the thread's header shows "1 needs
  you", or "1 more needs you" when the open one does too. Clicking it opens the next one.
- **NV4** **⌘K goes anywhere:** any thread, project, recent result or setting by name, opening
  settings on the right page.
- **NV5** **Settings the usual ways:** ⌘, (Ctrl+, on Windows and Linux), the app menu, and a
  Settings row at the bottom of the sidebar. The first two work with the sidebar hidden.

Thread view

A thread is one sheet beside the sidebar, and there's no bar across the window. Its header has the
title, the state and how many files changed, and names the project while the sidebar is hidden. The
side panel is a second sheet. It starts closed, and the button at the right of the header opens the
tool you used last. Changes, Terminal, Preview, Files, Usage and Info are named tabs in it. Search,
hiding the sidebar and what's wrong with the connection are in the sidebar. Everything in the conversation starts at one
left edge, which the composer shares. Pointing at a message shows its time and Copy.

Once a thread has started, the composer keeps the chip you can still change, the model. The
profile's stays while it has a limit to show, and the computer's when there's more than one.

Pinned threads, row actions, and usage

Pinned threads sit above every project, with their project beside them. Hovering a row swaps
its detail for a ⋯ menu, also on right-click. Usage is a built-in side-panel plugin: this
thread's share of the profile's limit, tokens, a per-turn trend, and subthreads; the full page
covers every profile and project.

### Settings

Reached from the gear at the bottom of the sidebar, or ⌘K. Five pages: General, Profiles,
Projects, Devices and GitHub. A project and Devices are below.

Settings: a project

Where projects choose where they run and which accounts they use. Runs on starts every new
thread's "where" chip; the default profile starts its profile chip, and only allowed profiles
appear in the picker. Allowed network hosts join this page when sandboxing does.

Settings: devices

One list for everything paired. atlas is the gateway: everything else connects to it. Grey tags
are automatic; your own are lighter, and "Add a tag" takes one word. lab-box is reserved for
work profiles (WR10), set from its ⋯ menu. The ⋯ menu renames, removes, or makes another
computer the gateway.

### Starting a thread

- **NT1** **New thread is just a composer.** ⌘N opens an empty thread in the project you're in,
  with the cursor in the composer. Type and press ⌘↵. No dialog.
- **NT2** **Defaults are shown, not asked.** Project: where you are. Profile: the project's
  default. Model and effort: the profile's. Where it runs: the project's default (WR5). They
  sit as chips in the composer, and every picker ends with an "Add…" row.
- **NT3** **Where it runs and the profile can change until the first message;** then they're
  locked. Moving a started thread to another profile will be a handoff: a new thread in the
  same worktree with a summary. Later. The model can change anytime (MS4).
- **NT4** **Projects choose accounts.** Each has a default profile and a list of allowed ones,
  so client work stays on the client's account and ten accounts never share one list. The
  picker is searchable, sorted by room left, with profiles out of room greyed.
- **NT5** **No account rotation.** meh never switches subscription accounts to get past a
  limit; Anthropic's consumer terms forbid using multiple accounts that way. Falling back to
  API-key profiles is fine.
- **NT6** **Titles write themselves** from the first exchange, short and specific. Rename from
  the row menu.
- **NT7** **Running somewhere new.** A computer without a checkout gets one when you send: the
  repo is cloned there and the project's setup script runs as usual. Anywhere and tags prefer
  computers that already have one (WR3). That computer needs GitHub access, which meh asks for
  if it's missing.

New thread

No dialog: an empty thread with the cursor in the composer. Where it runs, the profile and the
model are already picked; where and profile can change until the first message is sent, and
every picker ends with an "Add…" row. Each project allows only some profiles, so the list stays
short even with many accounts. Each agent has its own logo, in one color like every other icon,
so only a thread's state brings color.

### Where a thread runs

A computer, a tag, or anywhere. One chip, on every new thread. Profiles and
computers can also be kept to each other, for setups like a work account that may only use the
work laptop.

- **WR1** **Three kinds of answer.** The "where" chip lists Anywhere, then your tags, then
  computers, then "Add a computer…". It shows with a single computer too, so you can see where
  to add another. The list then leaves out Anywhere and tags, which would all be that one.
- **WR2** **Tags.** Every computer gets automatic ones: its system (mac, linux), its chip
  (arm64, x86-64), windows for WSL on a Windows PC, and gpu when it has one. You add your own,
  like work or big, in Settings, Devices. One word each; automatic tags can't be removed.
- **WR3** **A tag or Anywhere picks a computer when you send:** one that's online, has the
  profile signed in and is allowed to run it (WR9, WR10), preferring one that already has a
  checkout, then the one running fewest threads. The chip then shows the computer it picked,
  and the thread stays there.
- **WR4** **Nothing fits:** sending is refused with the reason ("no work computer is online",
  "Codex isn't signed in on any gpu computer", "Work Claude only runs on work computers"), and
  your message stays.
- **WR5** **A default per project.** A project's settings have Runs on: a computer, a tag or
  Anywhere. Left alone, it's the computer you used last.
- **WR6** **One tag at a time.** No combinations or rules. If you need "work and gpu" often,
  tag those computers with one word for it.
- **WR7** **Agents can choose too.** thread_start takes an optional on: a computer, a tag or
  anywhere, and computers lists what's available with its tags. Without on, a subthread runs on
  its parent's computer. Picking follows WR3, and nothing fitting is refused with the reason
  (WR4), which the agent sees.
- **WR8** **The windows tag means WSL on a Windows PC.** mehd itself runs on Linux there, and
  agents reach Windows tools through WSL; there's no native Windows mehd.
- **WR9** **A profile can be limited.** Its settings have Runs on: any computer, or one tag.
  Work Claude limited to work never runs anywhere else, whatever the project or the chip says.
- **WR10** **A computer can be reserved.** A reserved computer runs only profiles limited to
  one of its tags. A work laptop tagged work and reserved runs Work Claude and nothing
  personal. Both settings default to open, and most setups never touch them.
- **WR11** **The chips narrow each other.** Picking Work Claude leaves only work computers
  under "where"; picking a reserved computer leaves only its profiles. Choices that can't work
  stay visible, dimmed, with the reason, so nothing silently disappears.
- **WR12** **It keeps work and personal apart; it isn't a wall.** Workers refuse threads that
  break these rules, and sign-ins already stay on their own computer (T10). Every paired
  computer is still one trust zone (T11).

### Profiles and computers

- **PF1** **A profile is a harness plus an account, not a computer.** The pair is its identity;
  its name, defaults, allowed projects and where it may run (WR9) live in the shared state, on
  every gateway.
- **PF2** **Sign-ins are per computer.** A thread runs on one worker, so its profile must be
  signed in there. Anywhere and tags only pick computers where it is (WR3). A specific computer
  where it isn't shows "Not signed in on gpu-01" in the picker, with a sign-in button. Once per
  computer.
- **PF3** **Matched, not duplicated.** When a worker joins, it asks each agent which account
  it's signed in as, and the gateway attaches matches to your existing profiles.
- **PF4** **One settings folder per profile.** Two accounts for the same agent on one computer
  each get their own folder (CLAUDE_CONFIG_DIR, CODEX_HOME), so neither signs the other out.
  The first profile on a computer uses the agent's usual folder, so an existing login keeps
  working.
- **PF5** **API keys** are typed into an app, sent once through the gateway to the worker that
  runs the profile, and kept there: in the system keychain, or a file only your user can read
  where there's none. The gateway doesn't keep them.
- **PF6** **Added where you are.** A profile added from a project's picker is allowed in that
  project only. Other projects opt in from their settings.

Adding a profile

From the profile chip, without losing your message. The agent does the sign-in on the computer
that runs the thread; meh keeps the name, defaults and where it's allowed for every computer.

### Choosing a model

All three agents list the models an account can use, the effort levels each takes, and switch
models mid-session. meh's picker is a thin view over that.

- **MS1** **The agent owns the list.** Each worker asks its agents for the models of each profile
  and reports them, and the gateway keeps one list per profile for every client. meh keeps no
  model list of its own and uses the agent's names and descriptions. A listed model can still be
  refused by the account; the agent's error is shown as is.
- **MS2** **Two layers.** The profile sets the default model and effort. A thread can change
  them, and the choice sticks for that thread. No per-message switching.
- **MS3** **Effort follows the model.** Only the levels the chosen model supports are offered.
  If a model change makes the current level invalid, meh picks the model's default and says so.
- **MS4** **Changes apply from the next turn.** A change during a running turn waits for it to
  finish. The conversation records it as an activity line: "Switched to Sonnet, medium effort."
- **MS5** **Model, not agent.** The picker only shows the thread's own profile; switching
  profiles is a handoff (NT3).
- **MS6** **Limits where they apply.** When an agent reports a limit window for a specific
  model (Claude reports separate weekly windows for some models), the picker shows what's left
  beside it, and a model that's out of room is greyed with its reset time.
- **MS7** **Pi spans providers.** Pi's models are grouped by provider, and only providers the
  Pi profile has keys for are shown.
- **MS8** **Agents can choose too.** thread_start takes an optional model and effort, limited
  to the profile's list, so a parent can send quick checks to a cheaper model.

Model picker

Models and effort levels come from the agent, for this account. The profile is locked once the
thread has started.

### When a thread needs you

- **NY1** **Only a question stops a thread for you.** With auto-approve, the amber mark means
  the agent asked something (ask_user). Failures get the red mark. Nothing else colors a
  thread.
- **NY2** **Questions live in the conversation,** with the agent's choices numbered (press 1 to
  9), its own pick marked, and a free reply always possible. They're plainly the agent's, and
  an answer that looks like a password or key gets a warning before it's sent.
- **NY3** **One notification per question,** carrying the question, sent to one place (GW9).
  Answer anywhere; the rest clear.
- **NY4** **A limit pauses, it doesn't ask.** The thread pauses with the reset time, resumes by
  itself, and sends anything you typed meanwhile. A handoff to another profile comes later
  (NT3).
- **NY5** **Answered questions fold away** into one line: what was chosen, on which device, and
  when. The mark clears everywhere at once.

Needs you

A question is the only thing that stops a thread. The thread turns amber and one notification,
with the question, goes to the device you're most likely at. Answer with a number or in your
own words, from anywhere.

Needs you, answered

Once answered, the question folds into one line that says what was chosen, where, and when. The
amber mark clears everywhere, and the thread is simply running again.

Hitting a limit

A limit isn't a decision, so nothing turns amber. The thread pauses and picks up by itself when
the limit resets, and anything you type meanwhile is sent then. Moving the work to another
profile will be a handoff, later.

### When the sandbox says no (later)

- **SB1** **Later, with the sandbox.** The agent never waits: a blocked host or write fails
  like any command, and the agent is told why so it can adapt.
- **SB2** **A quiet line, not an alert,** saying what was blocked. If the agent can't go on
  without it, it asks you (NY1).
- **SB3** **Hosts are allowed per project, never per command.** "Allow for api-server" edits
  the project's list, logged and editable. Writes outside the thread's folder and secret reads
  can't be allowed from a thread.

Sandbox blocked something

For when sandboxing arrives. The agent isn't stopped: it's told the command failed and adapts.
A host can be allowed for the whole project with one click. Writes outside the thread's folder
can't be allowed.

### Finishing a thread

- **FN1** **The pull request is the finish line.** The Changes panel shows checks, approvals
  and review comments, and merges with the repo's default method.
- **FN2** **Review comments can go to the agent.** "Ask Claude to fix" sends the comment, with
  its file and line, into the thread.
- **FN3** **Review events are activity lines.** Only a failure or a change request marks the
  thread.
- **FN4** **Merged threads leave on their own** (R1), and the morning note lists them, with
  undo (R6).

Finishing a thread

Review happens in the Changes panel, and a comment can go straight to the agent. Merged threads
archive an hour later; the next morning's note lists them, with undo.

### Usage

Built in, but as a plugin, like Changes: a Usage tab in each thread's side panel, and a part of
each profile's page. Other plugins can read the same numbers with a usage permission.

- **US1** **Per thread:** tokens in, out and from cache, per turn and per subthread, and the
  share of the profile's limit window, estimated from the limit readings before and after each
  turn.
- **US2** **Money only where it's real.** API-key profiles show what was billed.
  Subscription profiles show tokens, and no money.
- **US3** **On each profile's page:** what's left of its limits, its last 14 days, and its
  heaviest threads.
- **US4** **Say where a number comes from:** "reported by Codex" or "estimated". Never a guess
  presented as a fact.
- **US5** **Stays with the thread** on its worker, with totals in the shared index, so the
  sidebar, plugins and every app see the same numbers, and nothing is sent anywhere else.

### What other tools do about archiving

Codex keeps its 15 most recent worktrees, deletes one when you archive its thread or pass that
limit, skips pinned and in-progress threads, and snapshots first. Cursor's archive can delete a
dirty worktree with no warning. Claude Code's desktop app only removes a worktree if git shows
the branch merged, which misses squash merges. Conductor and Orca leave it manual. Coder
archives after idle days, takes children with the parent, and sends a digest; deleting is a
later, separate step.

Lessons: keep hiding and deleting separate, decide "merged" from the PR rather than git
history, never destroy unsaved work, and say what was archived.

### When threads archive themselves

Archiving only hides a thread. Starting defaults, adjustable per project.

- **R1** **PR merged:** archive one hour after the merge. "Merged" comes from GitHub's PR
  state, so squash merges count.
- **R2** **PR closed without merging:** archive after three days.
- **R3** **Nothing to keep:** no changes, no commits and no PR, idle for a day. Covers
  questions and dead-end explorations.
- **R4** **Subthreads follow their parent.** Finished ones collapse right away and archive
  along with the parent.
- **R5** **Never automatically:** a thread that is running, waiting on you, paused, pinned, has
  running subthreads, or is open on a device. A thread with changes but no PR is never archived
  by itself; after a week meh asks.
- **R6** **Tell people:** a daily note like "archived 4 threads" with one-click undo. Archive
  is always reversible. Deleting a thread is a separate, explicit action.

### When folders get deleted

- **C1** **Only archived threads,** and only when nothing would be lost: no uncommitted
  changes, and no commits that aren't pushed or merged.
- **C2** **Stop everything first.** Every process the thread started (dev servers, watchers) is
  stopped before the folder goes; Orca has hit failed deletions from dev servers still writing.
- **C3** **Snapshot, then delete,** so an archived thread can be restored with its files.
- **C4** **Keep disk use bounded:** at most 20 worktrees per computer; past that, the oldest
  archived ones go first. A per-project cleanup script runs before deletion.

### Plugin ideas

PI1 to PI5 come from Junior, Sentry's agent runtime.

- **PI1** **PR upkeep.** Once a thread opens a PR it watches it: failed checks, conflicts and
  review comments wake the thread, which fixes them without bothering you. It only marks the
  thread when a person has to decide, and events that need nobody end with a quiet note. A
  person always merges.
- **PI2** **Watches and automations.** "Tell me when the checks fail", "every Monday, bump
  dependencies", "whenever this Sentry issue spikes, start a thread to investigate". mehd is
  always on, so scheduled and event threads are natural; watches expire on their own.
- **PI3** **Threads from issues.** Sentry, Linear and GitHub issues as thread starters, with
  the issue's context attached and event guidance for that kind of work.
- **PI4** **A guardian for actions that leave the computer.** Inside the worktree nothing asks.
  A push, a PR comment or an MCP write is checked against rules: allow, ask (as a normal
  question), or deny. Only people can authorize; tool output, events and other agents' text
  never can.
- **PI5** **Skills that bring their tools.** A skill can list the tools it uses, so loading it
  skips the agent's tool search.
- **PI6** **Mehdusa.** A small creature generated from your device key that lives at the bottom
  of the sidebar, mirrors the most urgent thread, and levels up only from merged pull requests.
  Can't die, never notifies, off by default.
  [Concept](https://claude.ai/artifact/HhXbDc5PKeqhSJuEhs7VdW).

## Visual language

meh should look like it doesn't need your attention, until it does. Grey and calm by default;
color only when something happened.

### Principles

- **V1** **Color means something happened.** meh has no brand color. Resting state is grey.
  Color appears only for state: amber when a thread needs you, blue while it runs, red when it
  fails. It sits on the mark, never on the words beside it. A quiet screen means nothing needs
  you.
- **V2** **Type does the work, not boxes.** Hierarchy comes from size and weight. Areas are
  separated by a change of background, not by lines.
- **V3** **A border means a boundary that matters.** Only an inline app (someone else's UI,
  running sandboxed), a dialog or popover, and a field in a form get one. The composer doesn't:
  its background is enough, and it nearly always has the cursor.
- **V4** **Monospace is for machine text only:** code, file paths, commands and diffs. Never
  labels, times or metadata.
- **V5** **Activity reads as sentences.** "Read 1 file, found 7 callers, edited refresh.rs"
  instead of a stack of tool-call rows. The steps are one click away.
- **V6** **The side panel is closed until you want it.** Its tools are
  named tabs inside it. The header shows how many files changed, but the panel never opens on its
  own.
- **V7** **One mark per state, everywhere.** The same mark in the sidebar, the header and
  notifications. Idle threads get no mark at all.

### Type

One family with a matching mono: Atkinson Hyperlegible Next and Mono, from the Braille
Institute. Easily confused characters (B and 8; 1, l and I) are drawn differently, which
matters in code, paths and branch names.

- Title · Fix token refresh race · 22 / bold
- Heading in a reply · What changed · 18 / bold
- Conversation · The refresh path has no guard. · 15 / 1.6
- Interface · Bump sqlx to 0.9 · 13
- Code · auth/refresh.rs B8 Il1 · 13 mono, 12 in diffs and output
- Small · Ctrl+N · 12

These five sizes are all there is. The wordmark is drawn to fit, and isn't text to
read.

### Color

- **Ink** · #191A1D conversation
- **Rail** · #0C0D0E sidebar, and around the sheets
- **Pick** · #202125 selected
- **Raise** · #232428 inputs, your messages, a question
- **Text** · #F1EFEB titles, and #DEDCD7 for reading
- **Quiet** · #A3A19C secondary text
- **Faint** · #8F8D88 hints, still readable on Raise
- **Needs you** · #F0B341
- **Running** · #7CC4DC
- **Failed** · #EF7B62

The greys lean slightly warm so long reading doesn't feel clinical. Diffs use blue for added
and orange for removed, with +/− marks, so they work for red-green color blindness. A light
theme uses the same rules on white, and meh follows the system's light or dark setting. Tokens
are defined once and generated for both the native shell and the web-view conversation.

### Status marks

- **Needs you** · Filled dot. The only thing that should pull your eye.
- **Running** · Slowly turning ring; still when motion is reduced.
- **Failed** · Cross. Checks failing, or the agent stopped with an error.
- **Done** · Grey check. Merged, or a finished subthread.
- **Paused** · Grey bars, with the time it resumes. Waiting on a limit; no action needed.
- **Idle** · No mark. Most threads, most of the time.

Each state differs in shape as well as color, so nothing depends on color alone.

### Words in the interface

- **V8** **Say what happened, in a sentence.** "Paused until 14:30." No dot-separated metadata
  strings.
- **V9** **Buttons say what they do.** "Mark ready for review", not "Submit". The same words
  carry through: the toast after says "Marked ready for review".
- **V10** **Show where foreign content comes from.** Inline apps are labelled with the MCP
  server that made them, e.g. "App from bench-tools".
- **V11** **One format per fact.** Limits: "71% of 5-hour left", "38% of week left". Events:
  clock time, "12:44". Durations: in words, inside a sentence, "Running for 3 minutes". A
  thread row's detail is its PR number, or why it's stopped. The dot alone says "needs you", so
  the title keeps its room.

## Architecture

The technical spec. Current picks first, with how sure we are.

- Desktop UI · Rust + GPUI (Zed's UI toolkit) + gpui-component for the shell; the conversation
  in a system web view · likely
- Conversation, inline apps · One system web view for the conversation, reused as you switch
  threads; apps are sandboxed iframes inside it · likely
- mehd · Rust, one small binary that runs as a worker, or a gateway and worker; shared state as
  a CRDT in SQLite; macOS and Linux (WSL counts) · sure
- Connection · HTTPS to the gateway: requests and Server-Sent Events; workers hold one outbound
  link · sure
- Agents · One adapter each: Claude Agent SDK, Codex app-server, Pi RPC mode; ACP or a terminal
  for the rest · likely
- Terminal · libghostty-vt 1.0 (stable C ABI), kept inside mehd · likely
- Plugins · WebAssembly components in mehd (Wasmtime, WIT), declarative UI · likely
- Network · Gateways on Tailscale or the local network (one at first); workers dial out to them
  · likely
- Sandbox · None at first; then the agents' own sandboxes; then Seatbelt or bubblewrap, with an
  egress proxy, if needed · guess
- GitHub · Each worker uses its own GitHub login, through gh, to push and to check pull
  requests · sure
- Phone · SwiftUI and Jetpack Compose on a shared Rust core, reusing the desktop's conversation
  web view · guess

### Gateway, workers and clients

Gateways are the only things that listen: meh's API and its authority. There can be several,
all equal; one is the normal case. The computers that run agents are workers: they dial out to
the gateways and own their threads. Apps talk only to a gateway. On a laptop-only setup it's
all one computer.

| Part | Holds |
| --- | --- |
| Gateway | The shared state, replicated to every gateway: devices with their keys and tags, settings (projects, profiles, where each project runs), and the thread index (title, state, worker, last message, usage totals). Also where notifications go. |
| Worker | Its threads: transcripts, the event log and each thread's state. Agents and their adapters, worktrees, terminals, dev servers, MCP servers and their secrets, sign-ins and API keys, the search index for its threads, and plugins that touch the repo. |
| Client | Drafts, window layout, the last open thread, and a cache that can be thrown away. Desktop app, phone app, the meh CLI. |

#### The parts

- **GW1** **One binary.** mehd is a worker; mehd --gateway is a gateway and a worker in one
  process, the usual setup on a server. The install picks for you (AD1), and "This Mac" in the
  first run is the same thing.
- **GW2** **Any number of gateways, all equal.** The first computer is installed with
  --gateway. More can be added on servers you choose. Each accepts writes and passes them to
  the others; there is no primary. Running one is the normal case, with the same code.
- **GW3** **Workers never listen.** Each dials out to every gateway it can reach (there are
  only one to three) and keeps those HTTPS links open. Commands come down them; events go up. A
  machine behind NAT, a cloud box or a WSL install works as long as it can reach one gateway.
- **GW4** **Apps connect to any gateway,** over one HTTPS connection, and never to workers. The
  gateway list is part of the shared state, so after connecting once an app knows the others
  and moves to another if its gateway goes away. Terminals, files and previews of a dev server
  reach apps through the gateway, so no port is opened anywhere else.

#### Threads

- **GW5** **A thread belongs to its worker.** The worker keeps its transcript and numbered
  event log and is the one place its state changes. Gateways forward commands to it and events
  from it; a gateway with no link to that worker forwards through one that has. Two apps acting
  on one thread through two gateways are put in order by the worker. If the worker is offline,
  a command is refused with "gpu-01 is offline", never queued, and your draft stays.
- **GW6** **Two streams per app:** a light one from the shared index with the state of every
  thread (sidebar, needs you, usage), and the full one, forwarded from the worker, only for
  threads on screen. Text streams live as it's written, but the log keeps whole messages and
  steps, not every fragment. An app that was away asks the worker for everything after the last
  number it saw.
- **GW7** **One thread, many apps.** Messages from any app join the thread's one queue in
  order, marked with the device. Drafts stay on their app. A "needs you" answered anywhere
  clears everywhere. Terminals are shared, sized to whoever typed last; opening a link or
  copying goes to the app you used last.
- **GW8** **Threads live and die with their worker.** Work is put on a specific computer,
  worktree and all, so its transcript stays there too. A worker that's off can't be read, but
  the index still shows each thread's title, state, last message and pull request. Deleting a
  thread whose worker is off leaves a marker the worker acts on when it's back.
- **GW9** **Notify in one place.** Notifications go to a desktop used in the last few minutes,
  otherwise to phones. Never both, even with several gateways: the thread's worker sends each
  one through a single gateway.

#### Keeping gateways in step

- **GW10** **Shared state is a CRDT.** Settings and devices are a log of small operations; the
  thread index is fields where the newest value wins, ordered by hybrid logical clocks so
  machine clocks don't matter. All of it lives in SQLite and is compacted as it goes. Gateways
  swap what the others haven't seen and always end up the same, with no leader and no majority,
  so one that sleeps or is cut off simply catches up.
- **GW11** **Every change is signed** by the device that made it, and gateways accept only
  changes from current members.
- **GW12** **Removal wins.** If a device is removed while it, or someone, changes something at
  the same moment, the removal stands and the device's later changes are dropped. Kept simple
  on purpose: a device is paired or not.
- **GW13** **Globally unique IDs** (ULIDs) for devices, projects, threads and events, so any
  gateway or worker can create them without asking.

#### Trust

- **GW14** **A device is its key.** Every app and every mehd makes an Ed25519 key on first
  start, kept in the system keychain where there is one.
- **GW15** **Pair once, with any gateway.** The app hands out one-time codes, inside the
  install command or a phone's QR, and the new device proves it holds the code through SPAKE2,
  so the code can't be watched or guessed offline. A code works once and expires after 10
  minutes. The new key reaches every gateway with the shared state. Removing a device takes
  effect at the gateway you used at once, and at the others as soon as the change reaches them.
- **GW16** **A new gateway prints a link.** Apps don't listen, so a gateway can't reach out to
  one, and meh never scans your network to find it. Instead the install prints the gateway's
  address as a link; you paste it into the app, which already knows the code it put in the
  command. If the gateway has a real certificate (Tailscale gives it one), clicking the link
  instead shows an Open in meh button that does the same; on a plain local address a browser
  would warn, so pasting is the way. Workers and phones never need this: their command or QR
  carries the address.
- **GW17** **Workers trust only gateway keys** listed in the shared state, and take orders only
  over their own links.
- **GW18** **Each thread has a token.** Its worker gets one, scoped to the thread's project and
  subthreads, signed by a gateway. meh's tools and the meh CLI in the thread carry it, and it's
  checked on every call, which is how MT1 holds.
- **GW19** **Every paired app can do everything.** View-only devices come later.

#### When something is down

- **GW20** **A worker goes offline:** its threads keep running if it's only lost the network,
  and catch up when a link is back. Meanwhile the sidebar shows them from the index, marked
  "gpu-01 is offline".
- **GW21** **A gateway goes down:** apps and workers move to another one. With a single
  gateway, threads keep running on the workers but no app reaches anything until it's back.
  That's accepted: it runs on a server you look after.
- **GW22** **A worker can't reach any gateway** (a cloud machine, a gateway at home with no
  public address): put it on your tailnet, or let the desktop app carry its link through ssh -R
  while that computer is awake.

#### Reaching the gateway

- **GW23** **Now:** over the local network, which is all a gateway listens on, plus Tailscale
  if the computer has it: to meh it's just another network. Phones away from home need
  Tailscale or another VPN.
- **GW24** **Later:** only gateways are ever exposed, so a public address (a real domain, ACME
  certificates, rate limits, maybe passkeys) changes gateways only. Workers don't change.

#### Two APIs

- **GW25** **App to gateway is meh's public API:** versioned and documented, used by the
  desktop and phone apps, the meh CLI, scripts, and anyone's own client. An app works with a
  gateway one release older, because phone apps update late.
- **GW26** **Worker to gateway, and gateway to gateway, are internal.** They change between
  releases, and every link tolerates one version of difference while machines update (ON6).

#### Settings

- **GW27** **Two places.** Gateways keep projects, profiles, and devices with their tags, in
  the shared state; each app keeps its own look, shortcuts and notification choices. Sign-ins
  and secrets stay on workers (T10).
- **GW28** **One project, several checkouts.** A project is one entry in the shared state; each
  worker with a checkout keeps its own path. Checkouts are matched by the repo's remote URL.

#### MCP servers

- **GW29** **Configured per project, started by the worker.** The project's server list is in
  the shared state; mehd's MCP proxy on the worker running the thread starts them, next to the
  agent. Their secrets are set per worker and stay there. Remote MCP servers are just URLs.
- **GW30** **Apps draw from the transcript.** It holds each tool call's input and result and,
  for MCP Apps, the app's HTML. An app's own tool calls go from the client through a gateway to
  the worker's proxy. Two clients showing the same app each run their own copy.
- **GW31** **No desktop-only servers.** Servers that need the screen in front of you, like your
  own browser or Figma desktop, aren't supported. A headless browser on the worker, shown in
  the Preview panel, covers most of what agents need.

### Harness adapters

Each agent gets an adapter in mehd behind one interface. Adapters turn everything into meh's
events, which is what the connection carries, and declare what their agent can do, so apps only
offer what works.

- **HA1** **Lifecycle:** start a thread with a profile, folder and sandbox; resume; fork; stop.
- **HA2** **Talking:** send a message with attachments, steer while a turn runs, interrupt,
  answer the agent's questions, list models and effort levels, switch model.
- **HA3** **Events out:** text as it streams, each step (read, edit, run, search, other) with
  its result, files changed, subthreads started and finished, "needs you", turn finished,
  errors, token use and cost, quota windows.
- **HA4** **Tools in:** how meh's own tools reach the agent. This differs per agent; see the
  table.
- **HA5** **Capabilities:** a list of flags (can steer, can fork, can switch model mid-thread,
  reports subthreads, reports quotas, supports inline apps) that the app reads.

|  | Claude Code | Codex | Pi | Any terminal agent |
| --- | --- | --- | --- | --- |
| Driven through | Claude Agent SDK, in a small Node sidecar | app-server (JSON-RPC) | RPC mode: JSON lines over stdin and stdout | A terminal |
| Live events | Yes | Yes | Yes | Screen only |
| Interrupt | Yes | Yes | Yes | Ctrl-C |
| Steer mid-turn | No. New messages wait for the turn to end; interrupt to redirect | Yes, a steer request on the running turn | Yes. Steer lands after the current tool calls; follow-ups wait for the end | No |
| Resume a thread | Yes | Yes | Yes, saved sessions | No |
| Subthreads | Sub-agents; their messages are tagged with the parent | Yes. Spawning, messaging, waiting on and closing sub-agents arrive as events, and each sub-agent has its own thread id | None built in | No |
| meh tools reach it as | An MCP server passed to the SDK | An MCP server in its config | A Pi extension, or the meh CLI | The meh CLI |
| Inline apps | Through the MCP proxy | Through the MCP proxy | No, unless an extension adds MCP | No |
| Tool hooks | Before and after each tool: deny, rewrite, or add context | Before and after each tool, through hooks.json that mehd installs | An extension can block a call or change its result | No |
| Quotas | Rate-limit events from the SDK | Rate-limit request and updates | Depends on the model provider | Not reported |

For Claude Code, meh's tools are an in-process MCP server passed to the SDK, running in one
Node sidecar per worker that hosts all of that worker's Claude threads; it's the biggest single
memory cost meh adds. Pi ships few features and adds the rest through extensions, so meh needs
a small Pi extension. Pi profiles default to API keys, because a Claude subscription through Pi
runs into the policy risk below.

### One turn, end to end: Claude Code

Sending a message to a Claude Code thread. Codex and Pi differ only in the adapter box. Drawn
with gateway and worker in one mehd; when they're apart, the connection, quotas and GitHub
boxes are the gateway, everything else, event log included, is the worker, and the worker's
outbound link joins them.

- **1** **You send a message from any device:** an HTTPS request to a gateway with the device's
  short-lived token.
- **2** **The gateway checks the device** and forwards the message down the worker's link. The
  worker appends it to the thread's event log with the next number.
- **3** **The Claude adapter picks it up** and passes it to the Agent SDK in the worker's Node
  sidecar, one per worker for all its Claude threads, with the profile's settings folder.
- **4** **Claude Code runs in the thread's worktree,** started with meh's tools attached as an
  in-process MCP server. No sandbox at first (S2).
- **5** **It calls the model API.**
- **6** **It reads, edits and runs commands in the thread's folder.** Nothing stops it going
  further; the worktree keeps its changes on its own branch.
- **7** **Tool calls to meh** (start a subthread, ask you something, show a preview) carry the
  thread's token to mehd, which checks it. They never go straight to your devices.
- **8** **Calls to your own MCP servers** pass through the MCP proxy, which also picks up any
  inline app to show.
- **9** **The adapter turns everything Claude Code reports** (text, steps, file changes, usage,
  quota windows) into meh events and appends them to the thread's log. The worker sends them up
  to the gateways, which update the shared index. Plugins see these events and can react.
- **10** **Every device watching the thread gets the new events** through its gateway. A device
  that was asleep asks for everything after the last number it saw.

### meh's tools for agents

meh drives agents through their own interfaces; these tools go the other way, from agents back
into meh. One mehd API, offered over MCP and as the meh CLI (meh thread start and so on). T3
Code's MCP is the closest reference; meh adds asking you, showing things, and GitHub.

|  | Tool | What it does, and its shape | Notes |
| --- | --- | --- | --- |
| Threads | thread_start | Start a subthread in its own worktree, branched from the parent. Defaults to the parent's profile and computer. `thread_start(prompt, title?, profile?, model?, effort?, on?) → thread` | on: a computer, a tag or "anywhere" (WR7). Refused with the reason if nothing fits. |
|  | thread_send | Send a message to a thread, or steer it mid-turn. `thread_send(thread, message, steer?)` |  |
|  | thread_wait | Wait for threads to finish or need you. `thread_wait(threads, until: "finished" \| "needs_you", timeout) → states` | How an agent fans out and gathers. |
|  | thread_read | Read a thread's result, or the part around a search hit. `thread_read(thread, around?, limit?) → summary, messages, changes` | Paged, so it stays cheap. |
|  | computers | List computers that could run a subthread in this project: name, tags, online, which profiles are signed in, running threads. `computers(tag?) → computers` | Read-only. Lets an agent pick a tag that will actually find a computer. |
|  | thread_list | List subthreads, or the project's open threads. `thread_list(scope: "children" \| "project", state?) → threads` |  |
|  | thread_stop | Interrupt a subthread. `thread_stop(thread)` |  |
|  | thread_search | Search past transcripts in this project. Each hit has a thread, an event number and a snippet. `thread_search(query, scope: "project" \| "thread", since?, limit?) → hits` | Later. See Search below. |
| You | ask_user | Ask a question and wait for the answer. `ask_user(question, choices?) → answer` | Marks the thread "needs you"; answer from any device. |
|  | notify | Tell you something without waiting. `notify(message)` | An activity line, with no mark and no alert. |
| Showing | show | Show something inline in the conversation. `show(content, kind: "markdown" \| "table" \| "chart" \| "html")` | Markdown, tables and charts draw natively; HTML goes in the isolated frame. |
|  | preview | Open a page or local port in the Preview panel. `preview(url \| port)` |  |
| GitHub | pr_open | Push the branch and open a pull request. `pr_open(title, body, draft?) → pr` | mehd does the push, with the worker's GitHub login. |
|  | pr_status | Read this thread's PR. `pr_status() → checks, reviews, comments` | From the worker's once-per-repo check, so no extra polling. |

- **MT1** **Scoped to the calling thread.** An agent sees its own project and its own
  subthreads, never other projects, devices, settings or profiles' credentials.
- **MT2** **Guard rails on fan-out.** Limits on how many subthreads a thread can start and how
  deep they nest, set per project, so a loop can't drain a profile's quota.
- **MT3** **Pull requests go through meh.** Agents commit in their folder and open pull
  requests with pr_open, so meh knows the PR belongs to the thread. A hook redirects git push
  to the default branch. That's guidance, not security: without a sandbox, the agent could push
  by other means.
- **MT4** **Plugins can add tools,** named after the plugin (for example linear.create_issue),
  and only with the permissions their manifest declares.
- **MT5** **Short descriptions.** Every tool description is read by the model, so they stay
  brief; agents that load MCP tools on demand pay almost nothing until they use one.

### Search

Later. Each agent keeps history in its own format, so meh builds this itself; each worker
already keeps its threads as normalized events.

- **SR1** **Full-text first.** mehd indexes each event as it's written, using SQLite's built-in
  full-text search. Small, fast, nothing new to run. Meaning-based search with embeddings can
  come later if full-text isn't enough.
- **SR2** **What's indexed:** your messages, the agent's replies, step summaries, commands run,
  files touched, and PR titles. Raw tool output stays out by default; it's large and noisy.
- **SR3** **Where it lives:** on each worker, for its own threads. Searching from an app asks
  every worker through a gateway and merges the results, saying which workers didn't answer. An
  agent's search stays inside its own project.
- **SR4** **Two ways in:** for you, through ⌘K "Jump to anything"; for agents, thread_search,
  then thread_read around the hit.
- **SR5** **Follows the thread's life.** Archived threads stay searchable; deleting a thread
  removes it from the index. Secrets that look like keys or tokens are masked before indexing.
- **SR6** **History from before meh** could be imported from each agent's own session files
  (Pi, for example, saves sessions per working folder). A one-time import, not a live
  dependency.

### Plugins

Third-party plugins come later; the built-in panels use this API first, so it's proven before
anyone else depends on it. The shape comes from Pi, whose extensions register tools and
commands, hook lifecycle events (and can block or change them), ask the user things and control
rendering; project extensions load only once the project is trusted. The runtime comes from
Zed: compiled to WebAssembly and sandboxed.

```
# plugin.toml
id = "changes"
name = "Changes"
api = "0.1"

[permissions]
repo = "read"
events = ["thread.changed"]
```

```
// src/lib.rs: meh's built-in Changes panel is an ordinary plugin
use meh_plugin_api::{self as meh, ui, Thread};

struct Changes;

impl meh::Plugin for Changes {
    fn panels(&self) -> Vec<meh::Panel> {
        vec![meh::Panel::new("changes", "Changes").icon("diff")]
    }

    fn badge(&self, _panel: &str, thread: &Thread) -> Option<u32> {
        let n = thread.changes().len() as u32;
        (n > 0).then_some(n)
    }

    fn view(&self, _panel: &str, thread: &Thread) -> ui::View {
        ui::list(thread.changes().iter().map(|f| {
            ui::row(ui::path(&f.path), ui::counts(f.added, f.removed))
                .on_open(ui::diff(f))
        }))
    }
}

meh::register_plugin!(Changes);
```

- **PX1** **What plugins can add:** side-panel views, how a step renders in the conversation,
  commands for ⌘K and the composer, tools for agents (through meh's MCP server and CLI), badges
  on threads, and settings pages.
- **PX2** **Hooks:** thread started, turn finished, needs you, PR changed, merged, before
  archive, before a folder is deleted, and before and after each agent tool call (see Steering
  at the right moment). Hooks can veto or change the outcome, which is how teams customize
  archive rules or run setup scripts.
- **PX3** **Plugins run in mehd on the worker,** next to the repo and the agents, and anything
  they run happens with the thread's own limits. Apps never run plugin code, so a plugin works
  on desktop and phone without changes.
- **PX4** **UI is declarative.** Plugins describe views with meh's own components (list, tree,
  diff, terminal, code, table, text, buttons, inputs), which each app draws natively in the
  visual language. For anything those can't do, a plugin can return an HTML view, shown in the
  same isolated frame as MCP inline apps.
- **PX5** **Permissions:** each plugin declares what it needs (read the repo, run commands,
  reach given hosts, see thread events, show HTML). meh shows that at install and enforces it,
  which matters more in an auto-approve world.
- **PX6** **State and sharing:** plugins store data per thread on its worker and per project in
  the shared state, so every app sees it and it survives restarts. Packages bundle plugins,
  skills, prompts and themes, installed from git with pinned versions. Plugins reload without
  restarting. Agents can write them, but a new plugin, or one whose permissions changed, waits
  for a person to approve it in an app.
- **PX7** **Runtime: WebAssembly components, as Zed does.** Plugins are compiled to WebAssembly
  and run by Wasmtime inside mehd, each in its own sandbox with only the permissions its
  manifest declares. The API is defined in WIT interface files, versioned per release, so a
  plugin built for an older version keeps working. Plugins are written in Rust first, like
  Zed's; WIT is language-neutral, so other languages can follow. The cost compared with Pi: no
  single-file TypeScript, and a compile step before reload.

### Steering at the right moment

From Junior, Sentry's agent runtime: rules arrive at the step where they apply instead of in
one long prompt. A model follows a short rule at the right moment better, and rules that don't
apply cost nothing. All three agents let the host step in around a tool call, so meh can do
this for any of them.

- **JS1** **Code first, text last.** If a hook can block or fix an action, it does; text is for
  choices that depend on meaning.
- **JS2** **Before a tool:** deny or redirect with the exact next step. git push to the default
  branch is refused with "use pr_open".
- **JS3** **After a tool:** a short note under the result, which stays unchanged. After a
  migration file changes: "run make check-migrations".
- **JS4** **On events:** a PR event wakes the thread with one line of guidance, such as "fix
  only failures this PR caused; never skip a check".
- **JS5** **At the next turn:** thread notes carry what changed while the agent was idle ("#482
  was approved").
- **JS6** **Steering never grants access.** It can't add credentials, widen the allowed hosts,
  or skip the sandbox.

### Quotas per profile

Tracked per profile from what the agents report on each worker, and collected in the shared
index. meh never reads credential files or calls undocumented usage endpoints.

- **Q1** **Codex:** app-server has a request that reads the account's rate limits and a
  notification that fires whenever they change. Each limit window reports percent used, window
  length and reset time.
- **Q2** **Claude Code:** the Agent SDK sends a rate-limit event with each response, including
  use and reset time for the 5-hour and weekly windows; that field isn't in the SDK's published
  types yet. Nothing shows until the first response. Claude profiles that run as a plain
  terminal use the status line's numbers instead.
- **Q3** **Don't hard-code windows.** Store whatever windows an agent reports, by name. Plans
  and windows change; a five-hour window that an agent stops reporting is shown as "not
  reported", never guessed.
- **Q4** **Say how fresh it is.** Claude only reports while a thread runs, so idle profiles
  show "as of 2 hours ago". A window past its reset shows as reset.
- **Q5** **One account, one quota.** A profile signed in on several workers still has one
  quota. Each worker tags its readings with the account the agent reports, and the shared index
  merges them.
- **Q6** **Hitting a limit** pauses the thread; see NY4 and NT5.
- **Q7** **API-key profiles** have no windows. They show spend per thread and per week, from
  the token and cost numbers the agent reports.

### Desktop UI

GPUI (Zed's toolkit, now standalone) or Slint draws the shell: sidebar, panels, composer,
dialogs. The conversation is a web view, so the toolkit's job is small. GPUI's weak spots:
pre-1.0, and screen-reader support lags. One small comparison measured about 88 MB idle for
GPUI against 142 MB for Tauri and 150 MB for Electron. We still need our own numbers.

### What a transcript holds

Every tool result and attachment is content. MCP already defines the shapes: text, images,
audio, resource links, embedded resources with a file type, and structured data, optionally
with an app. The agents' own tools return the same kinds.

- **TC1** **One content model.** Adapters turn every message, tool result and attachment into a
  list of typed blocks, using MCP's content types even for agents that don't speak MCP. One
  model for transcripts, search and every app.
- **TC2** **Steps fold away, results don't.** Tool calls collapse into activity sentences, but
  anything worth seeing that a step produced (an image, a file, a preview, an app) is lifted
  out of the fold and shown in the conversation as an attachment, labelled with the step that
  made it.
- **TC3** **One attachment component.** Images, files, HTML resources and MCP apps share one
  card: a fixed-height preview in the flow, with open, copy, save and "made by". Opening shows
  it full size in the side panel or the full window. An app is just an attachment whose preview
  is interactive.
- **TC4** **Renderers by type.** Each content type has a renderer: native for text, markdown,
  code, diffs, images, tables and JSON; web for HTML, MCP apps and anything a native renderer
  can't handle. Renderers are plugins (PX1), so a team can add one for its own file types.
- **TC5** **Large stays on the worker.** Big blocks (images, logs, files) are stored once on
  the worker that made them and fetched through the gateway when shown, so the live stream
  stays small and a phone never downloads what it doesn't open.

Web content turns up in many of these (HTML, apps, show, plugin views), and every MCP Apps host
runs apps as sandboxed iframes in a web page. So the conversation is a web view (IA7).

### Inline apps

The protocol is known work; drawing is settled by making the conversation a web view.

#### The protocol half: known work

An MCP App is a tool that points at a ui:// page of HTML. The page gets the tool's input and
result over JSON-RPC, and can call the server's tools, post into the conversation, update the
model's context, and ask to open links. The agent holds the MCP connection but can't show
anything, so mehd's MCP proxy acts as host for it.

- **IA1** **Say yes to apps.** The proxy tells your servers that meh can show apps. Servers
  only offer UI to hosts that say so and send plain text otherwise.
- **IA2** **Split the tools.** Tools marked app-only (refresh buttons, paging, form submits)
  are hidden from the agent and kept for the app.
- **IA3** **Fetch once, in mehd.** mehd reads and caches the app's HTML and sends it to apps
  over meh's own connection, so an app made on a server shows up on your laptop or phone.
- **IA4** **Route what the app asks for.** Tool calls and resource reads go app → mehd →
  server. A posted message becomes a message in the thread. Context updates join the agent's
  next turn. Links open in your browser after you confirm.
- **IA5** **Wall each app off.** Its own sandboxed frame and origin, no access to meh's tokens
  or data, and only the network domains the server declared (none declared means no network).
  Torn down when it leaves the screen.
- **IA6** **Tell the app where it is:** theme, size, desktop or phone, and display mode. The
  spec lets the host choose the mode (inline, fullscreen or picture-in-picture) and the
  container size, so showing an app in the side panel or a popup is within the rules.

#### Alternatives we ruled out

A native conversation with web islands: a web view floating over the window lags while
scrolling, hides any menu drawn over it, and has Wayland gaps. Capturing web views into
textures: young code, and the macOS path may need screen-recording permission. Bundling Servo
or Chromium: heavier, and Servo is untested with MCP Apps. All three stay possible later (IA9).

#### The decision

- **IA7** **The conversation is one system web view,** reused as you switch threads (each web
  view is its own process at tens of MB), and apps, HTML resources, show and plugin HTML views
  are sandboxed iframes in it, each with its own origin and declared domains. Sidebar, panels,
  composer and dialogs stay native. The phone app reuses the same page.
- **IA8** **Side panel and full window as extra homes** for any app or HTML view.
- **IA9** **Escape hatch:** the conversation is a self-contained page with one bridge to the
  shell, so a bundled engine (Servo, or Chromium as an optional download) could replace the
  system web view without touching anything else.
- **IA10** **Keep live apps few.** Only apps on screen run; the rest show a still picture.

### Sandbox

Not at first. Threads run with full access in their worktree, like Claude Code and Codex in
their own full-access modes. Everything you pair is one trust zone: an agent on one computer
can do what your user can there, including reading the gateway's keys if it shares the machine.
For servers, run mehd as its own user or in a VM if that matters.

When sandboxing comes, in this order: switch on the agents' own sandboxes (Codex's
workspace-write mode, Claude Code's sandbox), which costs little. Only if that isn't enough,
meh's own: Seatbelt on macOS, bubblewrap on Linux and WSL2, plus an egress proxy, since neither
can filter by host. Doing it ourselves brings three known problems: worktrees write into the
main repo's.git, so either mehd commits for the agent or each thread gets its own clone;
agents' sandboxes nested inside ours often fail; and sign-in tokens end up readable inside the
sandbox unless only tool runs are walled off. On Ubuntu 24.04 and later the default AppArmor
policy also blocks bubblewrap.

### GitHub

Each worker talks to GitHub with its own login, through gh: pushing, opening pull requests, and
checking their status once per repo. Gateways hold no GitHub credentials. Apps just listen.
Repeat checks that find nothing new are free against GitHub's limits, and webhooks can push
changes instantly if you allow them.

## Security and connection

Typing into a thread can run code on the computer running it, so every connection is treated
like remote access to it.

### The connection is plain HTTPS

Everything between apps and a gateway is plain HTTPS on one port: nothing unusual for
firewalls, proxies or inspection tools, and the same protocol works if a gateway later gets a
public address. Commands are requests; live updates come on Server-Sent Events. Each worker
holds one outbound HTTPS link to the gateway, and requests for it ride that link. WebSockets
are an optional speed-up for terminals, never required, since some proxies drop them.

Each update carries a number. A device that reconnects asks for "everything after number N" and
catches up exactly, which is what makes A4 work.

### Certificates

- **T1** **On a local network:** each gateway makes its own certificate, and apps and workers
  remember it when they pair or learn it from the shared state. A different certificate later
  is refused.
- **T2** **On Tailscale:** each gateway uses a real certificate for its ts.net name, which
  Tailscale fetches from Let's Encrypt once HTTPS is turned on for your tailnet. The private
  key is made on the gateway and Tailscale never sees it. Certificates are public record, so
  the gateway's machine and tailnet names show up in certificate logs; local network mode
  avoids that.
- **T3** **Always encrypted,** even inside Tailscale. TLS 1.3 only. No plain-HTTP mode.

### Who is allowed in

- **T4** **Every app and every worker pairs once,** with a one-time code the app hands out (in
  the install command, or a QR for phones), proven through SPAKE2. No passwords, no accounts.
- **T5** **Short-lived access.** Devices prove they hold their key to get a token from a
  gateway that expires in minutes. A removed device is refused as soon as the removal reaches a
  gateway (GW12); workers accept nobody directly.
- **T6** **Threads get scoped tokens** (GW18). A thread's tools can reach only its own project
  and subthreads, whatever the agent tries.
- **T7** **Tailscale identity is a second check,** never the only one.
- **T8** **Codes are short-lived.** A code works once and expires after 10 minutes, and five
  wrong tries cancel it. It sits in your shell history until then, which those limits make
  harmless. SPAKE2 means watching the network or guessing offline gets nothing.

### Defaults that limit damage

- **T9** **Only gateways listen,** and only on Tailscale or the local network you choose, never
  every interface. Workers and apps listen on nothing.
- **T10** **Credentials stay put.** Agent logins, API keys and GitHub logins live only on the
  worker that uses them. An API key typed in an app passes through a gateway once and is never
  read back. Gateways hold no GitHub credentials.
- **T11** **One trust zone.** Every gateway can start work on every worker, and with no sandbox
  an agent can read whatever its user can, including the gateway's keys on a shared machine. So
  a hijacked agent can reach every computer you've paired. Keep gateways few, and keep repos
  you don't trust off them.
- **T12** **Audit log** of every command (which device, what, when), kept by each gateway for
  the commands it handled, with a size cap.
- **T13** **Inline apps are walled off** (IA5).
- **T14** **No third-party plugins yet.** When they come, a new plugin, or one whose
  permissions changed, waits for a person to approve it in an app, even if an agent wrote it.
- **T15** **GitHub webhooks,** if turned on, reach a gateway on a separate port, only accept
  signed GitHub requests, and are passed to the worker. The main connection is never made
  public.
- **T16** **Signed releases** so you can check a download is really ours.

## Risks

Unanswered questions that could change the plan, biggest first.

- **High** **Claude subscription rules are moving.** The terms say other apps may not offer
  Claude sign-in or route requests through consumer plans; the support page says Agent SDK and
  third-party use still counts against plan limits for now. Since October, Max, Ultra and Team
  plans include API credits usable with the Agent SDK through an API key, a cleaner default. Pi
  signing in with a Claude subscription has the same problem, so Pi profiles use API keys. Get
  a proper reading of the terms (not legal advice) and support API keys from day one.
- **High** **The web-view conversation has to feel native.** One look across two rendering
  stacks, native menus over the conversation as separate windows, and smooth scrolling in long
  threads. If it feels like a web page in a frame, the fallback is a native conversation with
  web islands.
- **Medium** **"Light" is mostly up to the agents,** which use far more memory than meh will.
  Promise "near-zero overhead", and show memory per thread.
- **High** **No sandbox at first.** An auto-approved agent can do anything its user can on that
  computer, and a prompt injection in a repo or web page can make it. Say so at setup and on
  the download page, recommend a separate user or VM for servers, and bring in the agents' own
  sandboxes early.
- **Medium** **Pinned agents lag.** Claude Code and Codex ship most weeks, and their protocols
  move with them. Pin a tested range rather than exact versions, test against nightly builds,
  and let a device opt into "latest" at its own risk.
- **Medium** **The MCP proxy is new work.** mehd has to sit between each agent and your MCP
  servers, and needs testing with every agent.
- **Medium** **Phone notifications need a server.** On Android this is solvable without us:
  UnifiedPush lets you pick your own push server, self-hosted ntfy included. iOS has no such
  escape. Apple routes all background push through its own service, and only the holder of the
  app's signing key can send to it. Even ntfy's iOS app passes through ntfy's hosted relay. So
  an iOS meh app means either a small meh-run relay that sends content-free pings ("something
  needs you", fetched over your own connection) or no instant push on iOS. That is the one
  place meh's no-service stance bends. Separately, phones away from home need Tailscale to
  reach the gateway until it can have a public address (GW24).
- **Medium** **Quota numbers come from agents, not APIs.** Claude's per-window numbers only
  recently started arriving on every response and aren't in the SDK's published types yet; the
  status line has dropped its rate-limit fields before. Show "not reported" rather than a wrong
  number, and test it nightly.
- **Medium** **Plugins can undo "small" and "safe".** A WebAssembly runtime adds memory to
  mehd, and plugin code is a new way in, more so when agents can write plugins. Keep built-ins
  honest by using the same API, enforce declared permissions, require a person to approve new
  permissions (T14), and measure the runtime cost in the spike.
- **Medium** **Busy computers.** Each thread installs its own dependencies, runs its own build,
  and wants its own dev server on port 3000. Cap running threads per worker and queue the rest,
  give each thread a port (in PORT, which Preview reads), run the per-project setup script, and
  show disk use per worker.
- **Medium** **Too much at once.** The order of work below keeps each stage usable on its own:
  one computer and one agent before more computers, more agents, the phone or plugins.
- **Medium** **One trust zone** (T11). A hijacked agent on any paired computer can reach the
  rest. Being a point of failure is accepted; being a point of attack is what to watch. Keep
  gateways few and off machines running repos you don't trust.
- **Medium** **Transcripts grow.** Months of them, plus a search index, sit on each worker.
  Compress and compact archived threads, cap the terminal output kept, and make export easy. A
  worker that dies takes its threads with it; per-worker backup can come later.
- **Low** **One person per setup.** Devices are paired, not people, and nothing covers two
  people sharing a gateway. Fine for now; say so where it's downloaded.
- **Medium** **Permissions on shared state are the subtle part.** CRDTs themselves are well
  understood; who may change what, when changes and removals cross, is newer research
  (Byzantine-tolerant CRDTs, Ink & Switch's Keyhive). Keep the model to paired or not, signed
  changes, and removal wins, and test it with gateways cut off from each other.
- **Medium** **Accessibility.** GPUI's screen-reader support lags, and the conversation is a
  web view inside a native shell, so two accessibility trees have to meet. Include a
  screen-reader pass in the UI test.

## Order of work

Spikes first, then stages that are each usable on their own.

### Spikes

- **1** **UI test, about two days.** Build the shell in GPUI and in Slint around one web-view
  conversation: 500 messages, three live MCP apps, a diff panel. Measure memory, startup and
  scrolling on all three systems, and try a screen reader. Pick the toolkit; confirm the
  conversation feels native.
- **2** **Adapters.** Drive Claude Code (Agent SDK, one sidecar for several threads) and Codex
  (app-server) from mehd. Check the adapter table against real runs: sub-agent events,
  steering, resume, quota reporting.
- **3** **Gateway.** A gateway and a worker on two computers; pair an app and the worker by
  code; the worker dials out and holds its link. Stream a live thread through the gateway, drop
  the app and catch up exactly.
- **4** **Terms.** A clear answer on using Claude subscriptions through meh.

### Stages

- **A** **One computer, one agent.** mehd --gateway on your own computer, Claude Code,
  worktrees, the conversation, needs you, finishing with a pull request, meh doctor. Usable
  daily from here.
- **B** **More computers.** Workers dialing out, pairing by code, the "where" chip with tags
  and Anywhere, offline states.
- **C** **More agents and accounts.** Codex, profiles per project, the model picker, quotas and
  limits.
- **D** **Living with it.** Archiving, pins, usage, MCP apps in the conversation, hooks for
  steering.
- **E** **Phone.** The phone app and notifications, including the iOS decision.
- **F** **Later, in no fixed order.** Sandboxing, Pi, search, third-party plugins and the
  plugin ideas, a second gateway, handoff, a public gateway address.

## What changed when it was built

Stages A to D were built by 15 December 2026. This is where the program does something other than
the notes above, on purpose or because it isn't built yet.

### Sign-ins

The notes keep every key and sign-in on the computer that runs the agent (M4, PF2, PF5, T10,
GW27, GW29). Computers shouldn't have to be looked after one by one, so the gateway keeps what it
may, and lends it out:

| | Kept | Computers get |
| --- | --- | --- |
| API keys, MCP servers' secrets | On the gateway | A copy in memory, if they may run the profile or project |
| Codex, with "Sign in with ChatGPT" | On the gateway, which renews it | A token that lasts an hour, in memory |
| Codex, with its own sign-in | On each computer | |
| Claude subscriptions | On each computer | |
| GitHub | On each computer, by `gh` | |

- Claude subscriptions stay on each computer because
  [Anthropic's rules](https://code.claude.com/docs/en/legal-and-compliance) don't let other
  programs store them or pass them on. meh runs Claude Code's own sign-in and never sees the result.
- Those rules also say that the program can't be modified, and that none of its ways of signing in may
  be taken away. So meh asks Claude Code twice who it is: once with only its subscription, and once
  with nothing removed. What the second finds, such as Amazon Bedrock or a key, is an account of that
  device. Codex is asked the same way.
- "Sign in with ChatGPT" is OpenAI's way in for
  [open-source apps that run on your own computers](https://developers.openai.com/siwc/token-sharing-open-source.md).
  It doesn't say how much of the plan is left. Codex's own sign-in does.

### Other rules

- **GW14:** device keys and the gateway's secrets are in files only you can read. The system
  keychain isn't used yet.
- **GW18:** a thread's token is a random key made by its worker, not one signed by a gateway.
- **NT1:** Enter sends, and Ctrl+Enter (⌘Enter on a Mac) or Shift+Enter makes a new line.
- **ON2:** there are no apt or dnf packages. meh replaces its own files when it updates, and a package
  manager would still think it has the old version.
- **ON6:** a gateway brings workers to its version once that has run for 5 minutes, not when they
  connect. A version that keeps crashing then stops at the gateway, which goes back by itself.
- **ON8:** mehd installs only the agents you use: the ones signed in on that computer, and the
  ones a profile or a thread there needs. It removes one when its last profile goes.
- Built-in panels use a plugin API in Rust. Plugins in WASM wait for stage F.
- The terminal's screen is worked out in the app, with `alacritty_terminal`, not in mehd with
  libghostty-vt.
- Preview goes through the gateway, on an address of its own. Pages that use WebSockets, or that
  call `http://localhost:…` directly, don't fully work in it.
- Remote MCP servers that need OAuth aren't supported. A changed server list reaches an agent when
  it next starts, and progress notices from servers aren't passed on.
- A GitHub repository is typed as `owner/name` or an address, and is cloned on first use.
- An API key's organization isn't shown.
- An app opened large is a second copy that starts from the logged result.

- **A lost gateway** looks the same as one that's off, so the app has one page for both, and always offers
  another gateway. It keeps the old pairing until the new gateway says yes. A worker leaves a gateway only
  once that doesn't answer or doesn't let it in, and brings its threads and their projects along. A
  project the new gateway has for the same repository takes those threads in.

### The second version

The [overview](https://claude.ai/artifact/CZegTt5Hr3facq1VAnPtXH) has the rules this was built from,
with numbers of their own.

- **Groups** replace every other limit: a project's allowed profiles (NT4, PF6), limiting a profile to a
  tag (WR9), reserving a computer (WR10), and turning connectors on per project. A profile, connector,
  device or project is in one group or none. What's in a group is only for that group's projects, and
  what's in none is for all of them. Only an app can change one, so an agent can't let itself in.
- **What you used last** replaces every starting default: a project's profile and place (WR5), and a
  profile's model. If it's not possible any more, the next best is picked.
- **Archive times** are the same in every project (this replaces "adjustable per project" at R1 to R4).
- **Reminders** after an edit (JS3) are gone. Agents read a project's own instructions, and a hook still
  passes on what you say in the middle of a turn.

- **The first run** has three screens. Diagnostics are a switch on the first one, and nothing says what
  agents can do there: that's in the docs. Agents are installed and profiles made while a project is
  picked.
- **Adding a profile** is a small dialog: pick the agent, then how to sign in, and that starts at once.
  Codex's own sign-in isn't offered any more, because the ChatGPT plan does the same for every device.
  Profiles that use it, and accounts found on a worker, still work.
- **Each device has a page,** with its group, tags, and the versions of meh and its
  agents. The list says which are behind and why. Updates moved here from
  General. GitHub is an account of yours, not of a device, so its sign-in is under Connectors. Apps say their version when they connect, and the gateway keeps that and
  when they left.
- **The gateway moves** to one of its workers, or to a gateway you have already. For the second, the old
  one makes every connection, because the new one often can't reach it, as with WSL. Two gateways are
  never combined: you keep one's settings or the other's.
- **The queue** is in the log. A message sent while the agent works can be edited and removed until
  the agent takes it, in between two tool calls or when its turn ends. meh holds it until then,
  because neither agent gives one back. An agent that's only writing hears when it's done.
- **Asking and waiting** end a turn instead of holding it. `ask_user` returns at once, and `wait`
  takes the place of `thread_wait`. A pull request's news comes from what mehd already asks GitHub
  once a minute.
- **Checks** that don't show up within 90 seconds count as none.
- **Work shows in order, then folds.** While a turn runs, you see what the agent says and does as it
  comes, and the last line is what it's doing now. When the turn ends, or the agent asks you something,
  that folds into one line above the answer: "Worked for 4m 12s, 12 steps". If you've scrolled up into
  it or selected some of it, it stays open. What changed, the pull request and subthreads are buttons
  under the answer. This replaces the overview's rules for replies (RP) and the transcript (TR) where
  they differ.
- **There are no back and forward buttons,** only their keys (NV1). They took room beside the title
  that a thread's state needs more.
- **Subthreads of subthreads indent too** (this changes H3), so you see which one started them. They go at
  most two deep. A finished one stays while one it started goes on.
- **Your messages are on the right,** so you can find them while you scroll.
- **The type is Geist and Geist Mono** (this replaces Atkinson Hyperlegible, not the sizes), and
  titles are semibold, not bold. It's still one family with a matching mono. In Geist a capital I and
  a small l look nearly the same, so only machine text, in Geist Mono, tells them apart. The site
  and its docs use them too.
- **The docs look like the splash page.** Each page opens with a band in its colours: amber with the
  sun when it's light, near-black with the moon when it's dark. The docs follow the reader's system,
  not the time of day. On a phone, only the first page has the face.
- **An open question sits on the composer** (this changes NY2), so it's always in reach. It folds to one
  line while you scroll back, and a number key then opens it before it answers. A thread has one open
  question at a time.
- **Your answer is a message of yours** (this changes NY5), with the question above it. It's where you
  gave it, not where the question was asked, because agents often go on to explain after they ask. If
  the agent is still at it, your answer waits in the queue as any message does.
- **A turn with nothing for you** ends with the words “Nothing for you.”, which meh asks for when it
  wakes a thread. `mehd` then skips the notification, and the page shows its one line instead. A
  subthread isn't asked, because its last message goes to its parent.
- **Agents** are meh's own copies, on every device (this replaces ON8). mehd gets the newest from npm or
  Google and looks for a newer one once a day. For a while it ran the one already on the device, but
  that one goes stale where nobody opens a terminal, and an old agent doesn't list new models, so
  people had to know about them. npm's key is built in, so if npm ever changes it, meh's copies stay
  as they are until a release has the new one.
- **The oldest agents that work,** Claude Code 2.1.219 and Codex 0.150.0, are the oldest that were
  tried: a turn with a tool, hooks and a connector. What a Claude model needs is from Claude Code's
  own docs. Codex doesn't say what its models need, so there it's only what meh needs.
- **Limits belong to the profile,** so a thread's Usage tab no longer guesses its share of them (this
  replaces US1's estimate).
- **Settings come from people.** `meh` has no command for diagnostics or connectors, and the gateway
  refuses such a change from a worker. Only an agent at a shell would try. The gateway's own device may:
  whoever has its key can let in an app anyway.
- **Claude Code before 2.1.326** can't be told about connectors over stdin, only on its command line,
  which every user of the computer can read. There, the thread's key goes in the environment instead.

- **Antigravity** needs 1.5.28, not the overview's 1.5.5. From 1.5.17 to 1.5.27 one `agy` could
  disturb another's threads. It was built from Google's docs and the reports people filed, and its
  tests use a pretend `agy`. The options meh passes and the sign-in text it reads are in the real
  1.5.32, but no thread has run on it yet.
- **Its own MCP servers stay on** (CN4 allows for it). `agy acp` has a switch that might turn them
  off, `--include-default-customizations`, but its help doesn't say what it covers. The like one for
  agents, `inheritCustomizations`, also covers skills, rules and plugins, and meh's hooks are a plugin.
- **Its hooks are a plugin** in `~/.gemini`, since a Google account only works from that folder. A
  Gemini key and Agent Platform get a folder of their own under `~/.meh/accounts`.

### Where the notes don't say

- The snapshot before a folder is removed (C3) is a hidden git ref, `refs/meh/<name>`.
- Commits from a subthread on another computer travel through the gateway as a git bundle.
- "Where" lists your own tags and `gpu`, not every automatic tag. Macs get
  no `gpu` tag.
- Moving something to another group doesn't affect threads that are already running.
- A thread you bring back from the archive isn't archived again until something new happens in it.
- Deleting or restoring a thread takes its subthreads along. Deleting keeps the git branch. A
  subthread on a computer that's offline stays archived when its parent is restored.
- Failed checks wake the agent. Other pull request news is only noted, unless it waits for it.
- The audit log (T12) leaves out requests that only look, and shows a stretch of typing as one line.
- A computer or app that was removed gets a new identity when it joins again, because removal is
  final (GW12).
- Claude threads can't open or publish claude.ai artifacts. Claude Code leaves that off when another program runs
  it, and the switch that turns it on isn't documented.
- mehd refuses to run as root.

## Sources

- [GPUI becomes a standalone framework](https://alphasignal.ai/news/zed-spins-off-gpui-0-3-0-as-a-standalone-open-source-rust-ui-framework)
- [gpui-component](https://github.com/longbridge/gpui-component)
- [gpui-component web view](https://longbridge.github.io/gpui-component/docs/components/webview)
- [MCP Apps overview](https://modelcontextprotocol.io/extensions/apps/overview)
- [Codex app-server](https://developers.openai.com/codex/app-server)
- [Codex as an MCP server](https://developers.openai.com/codex/guides/agents-sdk)
- [Claude ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp)
- [T3 Code](https://github.com/pingdotgg/t3code)
- [Orca](https://github.com/stablyai/orca)
- [Conductor](https://www.conductor.build/docs)
- [libghostty-vt](https://docs.rs/libghostty-vt)
- [Claude Code sandbox options](https://code.claude.com/docs/en/sandbox-environments)
- [Docker Sandboxes (microVMs)](https://www.docker.com/blog/why-microvms-the-architecture-behind-docker-sandboxes/)
- [Tailscale HTTPS certificates](https://tailscale.com/kb/1153/enabling-https)
- [WebSockets vs Server-Sent Events](https://ably.com/blog/websockets-vs-sse)
- [GitHub API best practices](https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api)
- [Claude Code legal and compliance](https://code.claude.com/docs/en/legal-and-compliance)
- [Claude Agent SDK usage update](https://support.claude.com/en/articles/15036540)
- [Codex worktree cleanup](https://learn.chatgpt.com/docs/environments/git-worktrees)
- [Coder conversation auto-archive](https://coder.com/docs/v2.39/ai-coder/agents/platform-controls/chat-auto-archive/)
- [Claude Code desktop archiving and squash merges](https://claudeissues.com/issue/92061-archiving-a-desktop-session-never-deletes-its-worktree-when-the-pr-was-squash-me)
- [Cursor archive deleting worktrees](https://forum.cursor.com/t/archiving-an-agent-deletes-its-dirty-worktree-without-confirmation/167129)
- [Orca worktrees](https://onorca.dev/docs/model/worktrees)
- [Claude Code status line](https://code.claude.com/docs/en/statusline)
- [Agent SDK rate-limit events carry per-window usage](https://claudeissues.com/issue/91857-agent-sdk-rate-limit-event-already-carries-per-bucket-unifiedwindows-utilization)
- [T3 Code runtime modes](https://mintlify.wiki/pingdotgg/t3code/concepts/runtime-modes)
- [Orca sandbox plugin example](https://www.onorca.dev/plugins/prized-dev/orca-prized-plugin)
- [Claude Agent SDK custom tools](https://code.claude.com/docs/en/agent-sdk/custom-tools)
- [Pi RPC mode](https://unpkg.com/@earendil-works/pi-coding-agent@1.5.2/docs/rpc.md)
- [MCP vs CLI token use](https://www.checklyhq.com/blog/mcp-vs-cli-token-efficiency/)
- [Atkinson Hyperlegible](https://github.com/googlefonts/atkinson-hyperlegible)
- [Orca headless Linux server](https://raw.githubusercontent.com/stablyai/orca/main/docs/reference/headless-linux-server.md)
- [A deep dive into T3 Code](https://flaviocopes.com/t3-code)
- [Pi extensions](https://raw.githubusercontent.com/badlogic/pi-mono/main/packages/coding-agent/docs/extensions.md)
- [zed_extension_api crate](https://docs.rs/crate/zed_extension_api/latest)
- [Zed remote development over SSH](https://zed.dev/docs/remote-development)
- [systemd in WSL](https://learn.microsoft.com/en-us/windows/wsl/systemd)
- [Claude Agent SDK: supportedModels, setModel](https://platform.claude.com/docs/en/agent-sdk/typescript)
- [Codex model/list and effort](https://www.mintlify.com/openai/codex/api/models)
- [Pi models and thinking levels](https://pi.dev/docs/latest/rpc-commands)
- [Multiple Claude accounts and the consumer terms](https://usagebar.com/blog/can-i-have-two-claude-pro-accounts)
- [Junior: just-in-time steering](https://junior.sentry.dev/concepts/skills-and-plugins/just-in-time-steering/)
- [Junior on GitHub](https://github.com/getsentry/junior)
- [Claude Agent SDK hooks](https://code.claude.com/docs/en/agent-sdk/hooks)
- [Codex hooks](https://developers.openai.com/codex/hooks)
- [Pi extensions](https://pi.dev/docs/latest/extensions)
- [Life of a Zed extension: Rust, WIT, Wasm](https://zed.dev/blog/zed-decoded-extensions)
- [MCP Apps: host responsibilities and display modes](https://apps.extensions.modelcontextprotocol.io/api/documents/overview.html)
- [wry child web views](https://docs.rs/crate/wry/0.56.1)
- [wgpu-scry: system web views into textures](https://github.com/mark-ik/wgpu-scry)
- [Servo as an embeddable crate](https://simonwillison.net/2026/apr/13/servo-crate-exploration)
- [Servo inside Slint, Windows update](https://slint.dev/blog/servo-with-slint-update)
- [Slint wgpu texture import](https://docs.slint.dev/latest/docs/rust/slint/wgpu_28)
- [GPUI surface element (macOS only)](https://docs.rs/crate/gpui/0.2.2/source/src/elements/surface.rs)
- [cef-rs](https://github.com/tauri-apps/cef-rs)
- [Codex sub-agent events](https://hexdocs.pm/codex_sdk/Codex.Items.CollabAgentToolCall.html)
- [Steering Claude Code vs Codex mid-turn](https://github.com/tiann/hapi/issues/888)
- [Pi RPC commands](https://pi.dev/docs/latest/rpc-commands)
- [GPUI web view limits](https://docs.rs/crate/gpui-wry/0.5.0)
- [GPUI memory comparison](https://betterstack.com/community/guides/scaling-nodejs/gpui-rust-desktop-rendering/)
- [Sandboxing on Linux and WSL2](https://code.claude.com/docs/en/sandboxing)
- [Self-hosted push and iOS](https://laoujin.github.io/Atlas/research/2026-06-09-self-hosted-vs-cloud-push-notification-gateways-for-docker-home-labs-2026/)
- [libghostty-vt 1.0](https://saascity.io/blog/libghostty-1-0-terminal-library-2026)
