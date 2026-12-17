# Staying within the makers' terms

meh runs other companies' agents with people's own accounts. This is what their terms ask, how meh keeps to
it, and what makes sure. Read it before changing anything in `crates/mehd/src/adapter`, `crates/mehd/src/install`
or `agents/claude.mjs`. It's our reading, not legal advice. Checked on 17 December 2026.

## Our rules

Some are stricter than the terms, so nobody has to argue about where the line is.

| Rule | What makes sure |
| --- | --- |
| **The program is the maker's own.** meh gets it from them, checks their checksum, and never writes to it | `install/npm.rs`, `install/google.rs`. Nothing checks it again after that |
| **Its prompt is its own.** meh adds nothing to it and replaces nothing, for threads or for titles | The lists below, and a look at what the real programs send |
| **Only documented ways in.** The Agent SDK, `codex app-server` and `agy acp`, with options on a list | The lists below |
| **Signing in is the maker's own flow.** meh runs their command, or OpenAI's "Sign in with ChatGPT". It never reads Claude's or Google's sign-in | `Agents::sign_in`. Nothing at runtime |
| **One person's account does that person's work.** No sharing, and no switching accounts to get past a limit. A thread keeps its profile and pauses | A thread's profile can't change |
| **The agent says it's run by meh.** Codex and Antigravity get `clientInfo`, and Claude Code says it's run through the Agent SDK | `initialize` in both adapters |

### The lists

What isn't listed is refused when meh runs, before the agent sees it. So a new option is a choice somebody makes
here, not something that slips in.

| | List | Refuses |
| --- | --- | --- |
| **Codex** | `CODEX` and `CODEX_SETTINGS` in `adapter/terms.rs` | Any other method, field or `-c` setting, such as `developerInstructions`, `baseInstructions` or `model_instructions_file` |
| **Antigravity** | `ANTIGRAVITY` in `adapter/terms.rs` | Any other method or field, such as `_meta.antigravity.systemPrompt` |
| **Claude Code** | `MAY_SET` in `agents/claude.mjs` | Any other option. `claudeCode()` is the only way to start it, and always asks for its own prompt |

Before adding to a list: find the option in the maker's documentation, and check it against the terms below.

These run the real programs against a pretend API, with no account, and read what they send. Run them after
changing an adapter. They need `npm ci` in `agents/`:

```bash
cargo nextest run --locked -p mehd --test all --run-ignored only -E \
  'test(=claude::claude_code_keeps_its_own_prompt) or test(/^codex::/)'
```

Codex's prompt is compared with the one OpenAI publishes for that model. Nothing like it runs for Antigravity.

### How agents learn about meh

meh's MCP server says it, in the `instructions` that MCP has for this. Each program decides where that goes:

| | Where it ends up |
| --- | --- |
| **Claude Code** | [In the conversation](https://code.claude.com/docs/en/mcp), under its own heading for MCP servers |
| **Codex** | [With meh's tools](https://learn.chatgpt.com/docs/extend/mcp), as their description. It counts on the first 512 characters |
| **Antigravity** | [In a file the agent can read](https://antigravity.google/docs/mcp). So what matters most is in the tools' descriptions too |

A title is asked for in an ordinary message.

## What the terms say

### Claude Code

From [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance):

| They say | meh |
| --- | --- |
| "The Claude Code binary must not be modified", and it's "installed and run as published by Anthropic" | Does that |
| Nobody may "remove, disable, or restrict any authentication method built into it" | Every way works, as a profile. Within one profile the others are blanked, so that only the account you picked pays |
| "Each end user must authenticate with their own" key, subscription or cloud | Does that |
| Developers may not "collect, store, or intermediate Claude.ai credentials or session tokens" | They stay with Claude Code, on each device |
| Developers may not "offer Claude.ai login into their own applications, or … route requests through Free, Pro, Max, or Ultra plan credentials" | **Open,** below |
| An end user may sign in "to the unmodified Claude Code binary with their own Claude subscription" | What meh relies on |

They don't mention system prompts. The Agent SDK
[documents](https://code.claude.com/docs/en/agent-sdk/modifying-system-prompts) both adding to one and replacing it.

### Codex

Codex is [Apache 2.0](https://github.com/openai/codex/blob/main/LICENSE), so changing it would be allowed. meh doesn't.
From the [Sign in with ChatGPT terms](https://openai.com/policies/sign-in-with-chatgpt-terms/), for ChatGPT plans:

| They say | meh |
| --- | --- |
| No "splitting usage, rotating accounts, or otherwise bypassing usage limits" | Pauses at a limit |
| Requests come from "the user's local runtime or a remote runtime only that user controls" | Your own devices |
| Tokens are kept "local and under the user's control" | On your gateway. Workers get one for an hour, in memory |
| "Use the user's plan only for the application they connected" | Only Codex, in meh's threads |
| "Obtain express consent before background use" | You start every thread. **Open** for titles, below |

meh starts it [the way OpenAI describes](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server).
It also turns off `supports_search_tool` in the list of models, because
[that fails on a plan](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations). The prompts in
that list stay as they are.

### Antigravity

From the [Antigravity terms](https://antigravity.google/terms):

| They say | meh |
| --- | --- |
| "Running the unmodified Antigravity harness through its supported interfaces", such as "a third-party user interface (e.g., via agent client protocol)", "is permitted" | Does that |
| So is setting it up through "MCP servers, skills, rules, hooks, plugins, or supported prompt extensions" | An MCP server and a small plugin |
| Its sign-in isn't used "directly within third-party software" | Stays with `agy` |
| It isn't "a raw model proxy for an external agent loop" | It runs its own loop. A title is one question about a thread it ran |

## Open

Only their makers, or the person who publishes meh, can settle these. Most important first.

1. **Claude subscriptions.** One page lets people sign in to an unmodified Claude Code that another product runs.
   The [Agent SDK's](https://code.claude.com/docs/en/agent-sdk/overview) says that products need approval to offer
   "claude.ai login or rate limits", and meh uses the SDK and shows both. Ask Anthropic. API keys are fine either way.
2. **Logos.** The app shows all three makers', in one colour. Anthropic's
   [guidelines](https://www.anthropic.com/legal/trademark-guidelines) want approval first and allow no change of
   colour. [Google](https://about.google/brand-resource-center/rules/) also wants its own artwork, unaltered. Plain
   names need no permission.
3. **Commercial terms.** Anthropic asks whoever runs Claude Code in a product to agree to its
   [Commercial Terms](https://www.anthropic.com/legal/commercial-terms).
4. **Artifacts.** Claude Code [turns them off](https://code.claude.com/docs/en/artifacts#availability) by default in
   the Agent SDK. For subscriptions, meh turns them on with `CLAUDE_CODE_ARTIFACT`, which isn't documented.
5. **A Gemini API key.** [Its terms](https://aistudio.google.com/docs/terms) say, for agentic services: "You will not
   automatically bypass any requests for human confirmation." meh runs `agy` with `--dangerously-skip-permissions`,
   which is Google's own option, and says yes to what it still asks.
6. **Titles on a ChatGPT plan.** They use a little of the plan after a turn. meh doesn't say so when you connect it.
