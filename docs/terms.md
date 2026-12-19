# Staying within the makers' terms

meh runs other companies' agents with people's own accounts. This is what their terms ask, how meh keeps to
it, and what makes sure. Read it before changing anything in `crates/mehd/src/harness`, `crates/mehd/src/adapter`,
`crates/mehd/src/install` or `agents/claude.mjs`. It's our reading, not legal advice. Checked on 17 December 2026.

## The short answer

| | Allows | Doesn't allow | Expects |
| --- | --- | --- | --- |
| **Anthropic** | Running the unmodified Claude Code from another product. A person signing in to it with their own subscription. Settings, hooks and MCP servers are documented for that | Changing the program. Taking away a way to sign in. Passing on or storing a Claude sign-in. Paying for or reselling someone's use | API keys from products. "Ordinary, individual usage" of a plan. Approval before a product built on the Agent SDK offers claude.ai login. We're told [signing in the way meh does](#signing-in-to-claude) is fine |
| **OpenAI** | Building on `codex app-server`, "a deep integration inside your own product". Using a ChatGPT plan from an open-source app, through "Sign in with ChatGPT" | Getting around limits by switching or splitting accounts. Using one person's plan for another's work | The app says who it is, in `clientInfo`. The plan is only used by the app it was connected to |
| **Google** | Running the unmodified `agy` through ACP, with MCP servers, hooks and plugins. It says so in as many words | Using its sign-in outside `agy`. Changing or bypassing it. Using it as a plain model behind another agent | One person per account |

None of them says anything about system prompts or lists of tools. Those we leave alone because of the
[cache](#the-cache).

## Our rules

Some are stricter than the terms, so nobody has to argue about where the line is.

| Rule | What makes sure |
| --- | --- |
| **The program is the maker's own.** meh gets it from them, checks their checksum, and never writes to it | `install/npm.rs`, `install/google.rs`. Nothing checks it again after that |
| **Its prompt is its own.** meh adds nothing to it and replaces nothing, for threads or for their names | The lists below, and a look at what the real programs send |
| **Its list of tools is its own.** An MCP server, hooks and the [skills people picked](#skills) are all meh adds. The hooks only tell meh that a tool is done, so what you say mid-turn gets through, and what Claude planned to carry on with by itself. They never say anything to the agent. meh's tools only come from the MCP server, never from an option that adds tools, such as Codex's `dynamicTools`. Where a program puts an MCP server's tools is up to it | The same |
| **Only supported ways in.** The Agent SDK, `codex app-server` and `agy acp`, with options on a list | The lists below. Environment variables aren't on them |
| **Signing in is the maker's own flow.** meh runs their command, or OpenAI's "Sign in with ChatGPT". It never reads Claude's or Google's tokens | `Agents::sign_in`. Nothing at runtime |
| **One person's account does that person's work.** No sharing, and no switching accounts to get past a limit. A thread keeps its profile and pauses | A thread's profile can't change |
| **The agent says it's run by meh.** Codex and Antigravity get `clientInfo`, and Claude Code says it's run through the Agent SDK | `initialize` in both sessions |

### The lists

What isn't listed is refused when meh runs, before the agent sees it. So a new option is a choice somebody makes
here, not something that slips in.

| | List | Refuses |
| --- | --- | --- |
| **Codex** | `RULES` and `SETTINGS` in `harness/codex/terms.rs` | Any other method, field or `-c` setting, such as `developerInstructions`, `baseInstructions`, `dynamicTools` or `model_instructions_file` |
| **Antigravity** | `RULES` in `harness/antigravity/terms.rs` | Any other method or field, such as `_meta`, which can change its prompt and which tools it lists |
| **Claude Code** | `MAY_SET` in `agents/claude.mjs` | Any other option. `claudeCode()` is the only way to start it, and always asks for its own prompt |

Before adding to a list: find the option in the maker's documentation, and check it against the terms below.

The tests in `crates/mehd/tests/all/harness` check that meh and the real programs fit together. They run them with a pretend
model and no account, and read what they send. On Linux, `./dev test` runs them when an adapter or a program's version
changes. To run them yourself:

```bash
scripts/agents-for-tests.sh
cargo nextest run --locked -p mehd --test all --run-ignored only -E 'test(/^harness::/) - test(/real::/)'
```

None runs the real Antigravity. A pretend one, `tests/data/antigravity.mjs`, stands in for it, so those check meh and not
Antigravity.

`claude` and `codex` check the prompt, the tools and which account pays. `gone` checks that a thread goes on after
its session's files are deleted. `work` checks that an agent fixes a bug, gets its port, uses meh's tools and remembers
it all after a restart. `idle` checks that it goes on after its agent exits between two turns, that Antigravity moves to a new version there, that meh knows
what Claude planned to carry on with by itself, and that an idle agent stops, comes back in the same session and leaves
a dev server running. `hearing` ends the agent, and meh with it, at each point of a message's way, and checks that it
hears it exactly once.

`real` has the same work done by a real model, with the same checks, once for each agent. That shows whether the pretend
one still behaves like it, and prints what the real one did. It uses your accounts, so run it now and then, such as when an agent's new version changes a lot:

```bash
cargo nextest run --locked -p mehd --test all --run-ignored only --success-output final -E 'test(/^harness::real::/)'
```

Claude Code is compared with itself, run without meh. Codex's prompt is compared with the one OpenAI publishes for that
model. Nothing like it runs for Antigravity.

### The cache

A maker keeps the start of each request ready, so it doesn't have to read it again on every turn. It holds the
tools, then the system prompt, then the conversation, and a change to one throws away
[everything after it](https://code.claude.com/docs/en/prompt-caching). That's slower, uses up a plan faster and
costs the maker more. So a thread starts with exactly what the program sends without meh, and that never changes on
the way.

- **Claude Code:** its tools and its prompt are the same, byte for byte, as when it's run by itself. meh turns four of
  its tools off, and adds its own. Neither shows up there, because of
  [tool search](https://code.claude.com/docs/en/prompt-caching#denying-an-entire-tool). Without that, as on some
  older cloud models or with it turned off, they would, but from the first turn on.
- **Codex:** its prompt is the one OpenAI publishes. meh's tools come after its own, and stay the same for the
  whole thread.
- **Antigravity:** gets meh's MCP server like any other, so it only lists the tools' names. Not measured.
- **Names of threads:** [below](#what-names-a-thread). A request of its own, which doesn't touch the thread's cache.

Changing a thread's model halfway starts the cache again. That's the person's choice. So is letting an extension they're
trying [run its program](extension-programs.md#a-program-youre-trying): the agent is started again with one more MCP server. Claude
Code and Antigravity only list its tools' names, so most of the cache should hold. Codex reads the conversation again once.
Not measured.

### Connectors' tools

One connector can have 80 tools and more, whose definitions are longer than most conversations. So every agent in meh has to
look tools up when it needs them, by itself. meh doesn't build that for one that can't, and doesn't add it.

| | Looks tools up | Seen |
| --- | --- | --- |
| **Claude Code** | With its tool search. It starts with their names | Yes |
| **Codex** | Inside its `exec`. It starts with the servers' names and the first 250 characters of what each says | Yes |
| **Antigravity** | Starts with their names, [by its docs](https://antigravity.google/docs/mcp) | No |

- **One exception:** GPT-5.5 on a ChatGPT plan gets every definition. It needs OpenAI's `tool_search`, which
  [a plan doesn't take](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations).
- **meh's own tools in Codex** are always in view, with
  [`omit_tools_from`](https://learn.chatgpt.com/docs/config-file/config-reference). They're few, and Codex would
  cut off most of what meh says about itself.

The tests [above](#the-lists) give Claude Code and Codex a pretend connector with 80 tools, and fail if a request has
their definitions. An agent that's new gets the same test before it's added.

### How agents learn about meh

Codex and Antigravity start meh's MCP server as a program, `meh mcp`. Claude Code gets it
[inside the Agent SDK's process](https://code.claude.com/docs/en/agent-sdk/custom-tools), and sees an MCP server like any
other. It also says what meh is, in the `instructions` that MCP has for this. Each program decides where that goes:

| | Where it ends up |
| --- | --- |
| **Claude Code** | [In the conversation](https://code.claude.com/docs/en/mcp), under its own heading for MCP servers |
| **Codex** | [With meh's tools](https://learn.chatgpt.com/docs/extend/mcp), as their description. It counts on the first 512 characters |
| **Antigravity** | [In a file the agent can read](https://antigravity.google/docs/mcp). So what matters most is in the tools' descriptions too |

### Skills

The skills people switch on under Settings > Skills go to each agent the way its maker documents. That's the person's
own setup, as with their MCP servers. With skills on, only the program's own list of skills grows. Its tools stay the same.

| | How | Where the list ends up |
| --- | --- | --- |
| **Claude Code** | As a [plugin](https://code.claude.com/docs/en/agent-sdk/plugins), one for each repository. It holds skills and nothing else, so no hooks and no MCP servers | In the conversation |
| **Codex** | As a folder, with [`skills/extraRoots/set`](https://learn.chatgpt.com/docs/app-server) | In the conversation. It gives names, not descriptions |
| **Antigravity** | As a folder in ACP's [`additionalDirectories`](https://agentclientprotocol.com/protocol/v1/session-setup), only if it says it takes them | In its system prompt, which Antigravity writes itself |

When a message names a skill, as in `/ship` or `$ship`, meh writes that name the way the agent's maker says to call it:
`/acme-skills:ship` for Claude Code, `$acme-skills:ship` for Codex and `/ship` for Antigravity. The rest of the message
stays as it was typed.

The app's list of skills to pick from comes from the agent too, with the Agent SDK's `supportedCommands()` and Codex's
`skills/list`. If the thread's agent isn't running, meh starts the program for it, in the thread's worktree or the
project's folder, and sends no message. Claude Code gets `disableAllHooks` then, and no commands for signing in, so typing
`/` never runs what a repository put in its settings.

### What names a thread

The agent does, if it names its threads itself. Otherwise meh asks it once, when the thread starts, from what you asked.
`names_threads` in the adapter's `CAPABILITIES` says which. A thread that already has a name costs nothing.

| | |
| --- | --- |
| **Claude Code** | Names each session by itself. meh reads that with the Agent SDK's [`getSessionInfo()`](https://code.claude.com/docs/en/agent-sdk/typescript#getsessioninfo) and asks for nothing. What's too short to name, such as "Fix it", it leaves until you say more. Until then, or if you turned names off in Claude Code, the thread keeps the start of what you asked |
| **Codex** | `app-server` doesn't name threads. meh asks in an ordinary message, to the program as it is, without meh's tools |
| **Antigravity** | The same. Nobody has looked whether `agy acp` can name them |

### What says that an agent heard something

Each message to an agent has an ID that meh makes, and the agent's own session says which ones it has. meh asks before
it says anything again after a crash, and only once the old process is gone. It reads no session file itself, and nothing
it asks shows up in a conversation or costs anything.

| | The ID | How it says so while it runs | How its session is asked |
| --- | --- | --- | --- |
| **Claude Code** | The message's `uuid` | `user_message_uuids` in what it answers. For one sent mid-turn that comes only at the end, so its session is asked after each tool too | The Agent SDK's [`getSessionMessages()`](https://code.claude.com/docs/en/agent-sdk/typescript#getsessionmessages) and `getSessionInfo()`, in a thread of its own with at most 512 MB, for at most 30 seconds |
| **Codex** | `clientUserMessageId` | The user message it starts on has that ID. "OK" to `turn/steer` doesn't say it read it | `thread/turns/list`, in a new `app-server` that doesn't open the thread |
| **Antigravity** | None | Its first output after it | It can't be. So it hears the message again, with a warning |

Both agents name a message a moment before they save it: up to 60 ms for Claude Code, and 5 ms for Codex. So the last one
an agent named is asked about too, until its turn ends, it compacts, or it names the next one. After Claude Code compacts,
its session no longer lists what came before. If neither the message nor the last one before it is there, it can't say.

## What the terms say

### Claude Code

From [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance):

| They say | meh |
| --- | --- |
| "The Claude Code binary must not be modified", and it's "installed and run as published by Anthropic" | Does that |
| Nobody may "remove, disable, or restrict any authentication method built into it" | Every way works, as a profile. Within one profile the others are blanked, so that only the account you picked pays |
| "Each end user must authenticate with their own" key, subscription or cloud | Does that |
| Developers may not "collect, store, or intermediate Claude.ai credentials or session tokens" | They stay with Claude Code, on each device |
| Developers may not "offer Claude.ai login into their own applications, or … route requests through Free, Pro, Max, or Ultra plan credentials" | meh has no Claude login of its own, and makes no requests with a plan. Claude Code does both |
| An end user may sign in "to the unmodified Claude Code binary with their own Claude subscription" | What meh relies on |

The [Consumer Terms](https://www.anthropic.com/legal/consumer-terms) forbid using a plan "through automated or non-human
means", unless with an API key or "where we otherwise explicitly permit it". Anthropic
[says](https://support.claude.com/en/articles/15036540) that the Agent SDK, `claude -p` and third-party apps "still draw
from your subscription limits". So they work with a plan, but that isn't the same as a permission for meh.

#### Signing in to Claude

meh's maintainer was told that signing in with a subscription is fine for an app that keeps to these rules, as
[T3 Code](https://github.com/pingdotgg/t3code) does. We have nothing in writing from Anthropic. How meh does it:

- It runs Claude Code's own `claude auth login`, unmodified, on the device where Claude Code will run.
- You sign in on Anthropic's page, in your own browser. meh opens the link that Claude Code prints.
- The page ends with a code. You paste it into meh, and meh types it into that command.
- Claude Code gets the tokens and stores them. meh only looks whether it's signed in. It never reads the tokens,
  sends them anywhere or calls Anthropic with them.

T3 Code signs people in the same way. meh is stricter in two others: T3 Code adds to Claude Code's prompt, and reads
Claude's token to ask Anthropic about limit resets. Don't copy those.

The Agent SDK [documents](https://code.claude.com/docs/en/agent-sdk/modifying-system-prompts) both adding to a prompt and
replacing it. So neither counts as changing the program.

### Codex

Codex is [Apache 2.0](https://github.com/openai/codex/blob/main/LICENSE), so changing it would be allowed. meh doesn't.
From the [Sign in with ChatGPT terms](https://openai.com/policies/sign-in-with-chatgpt-terms/), for ChatGPT plans:

| They say | meh |
| --- | --- |
| No "splitting usage, rotating accounts, or otherwise bypassing usage limits" | Pauses at a limit |
| Requests come from "the user's local runtime or a remote runtime only that user controls" | Your own devices |
| Tokens are kept "local and under the user's control" | On your gateway. Workers get one for an hour, in memory |
| "Use the user's plan only for the application they connected" | Only Codex, in meh's threads |
| "Obtain express consent before background use" | You start every thread. **Open** for their names, below |

meh starts it [the way OpenAI describes](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server).
It also turns off `supports_search_tool` in the list of models for those that would send OpenAI a `tool_search`, because
[that fails on a plan](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations). Models with
`code_mode_only` look tools up inside Codex and send none, so they keep it. The prompts in that list stay as they are.

### Antigravity

From the [Antigravity terms](https://antigravity.google/terms):

| They say | meh |
| --- | --- |
| "Running the unmodified Antigravity harness through its supported interfaces", such as "a third-party user interface (e.g., via agent client protocol)", "is permitted" | Does that |
| So is setting it up through "MCP servers, skills, rules, hooks, plugins, or supported prompt extensions" | An MCP server, a small plugin and the skills people picked |
| Its sign-in isn't used "directly within third-party software" | Stays with `agy` |
| It isn't "a raw model proxy for an external agent loop" | It runs its own loop. A thread's name is one question about a thread it runs |

## Open

Only their makers, or the person who publishes meh, can settle these. Most important first.

1. **Logos.** The app shows all three makers', in one colour. Anthropic's
   [guidelines](https://www.anthropic.com/legal/trademark-guidelines) want approval first and allow no change of
   colour. [Google](https://about.google/brand-resource-center/rules/) also wants its own artwork, unaltered. Plain
   names need no permission.
2. **Commercial terms.** Anthropic asks whoever runs Claude Code in a product to agree to its
   [Commercial Terms](https://www.anthropic.com/legal/commercial-terms).
3. **Codex's hook.** Codex wants a person to [look at a hook](https://learn.chatgpt.com/docs/hooks) before it runs. meh
   tells it that meh's own is fine, with `hooks.state`, which isn't documented. It never does that for others. The
   documented way, `--dangerously-bypass-hook-trust`, would let all of them run.
4. **A Gemini API key.** [Its terms](https://aistudio.google.com/docs/terms) say, for agentic services: "You will not
   automatically bypass any requests for human confirmation." meh runs `agy` with `--dangerously-skip-permissions`,
   which is Google's own option, and says yes to what it still asks.
5. **Names of threads on a ChatGPT plan.** Each uses a little of the plan when a thread starts. meh doesn't say so when
   you connect it.
6. **Antigravity's switches.** `--gemini-dir` and `AGY_CLI_DISABLE_AUTO_UPDATE` aren't in Google's documentation. They
   say where its settings are and that meh updates it.
7. **Claude subscriptions, in writing.** The [Agent SDK's page](https://code.claude.com/docs/en/agent-sdk/overview) still
   says that products need approval to offer "claude.ai login or rate limits". meh uses the SDK and shows both. We're
   [told it's fine](#signing-in-to-claude). API keys are fine either way.
