import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const fromModule = (module) => (typeof module?.getBuiltinModel === 'function' ? module.getBuiltinModel : undefined);
const builtinModelOf = async () => {
  try {
    const found = fromModule(await import('@earendil-works/pi-ai/providers/all'));
    if (found) return found;
  } catch {}
  const entry = process.argv[1];
  if (!entry) return undefined;
  let at = dirname(resolve(entry));
  for (let depth = 0; depth < 12; depth += 1) {
    for (const candidate of [
      join(at, 'node_modules', '@earendil-works', 'pi-ai', 'dist', 'providers', 'all.js'),
      join(at, '@earendil-works', 'pi-ai', 'dist', 'providers', 'all.js'),
    ]) {
      if (!existsSync(candidate)) continue;
      try {
        const found = fromModule(await import(pathToFileURL(candidate).href));
        if (found) return found;
      } catch {}
    }
    const up = dirname(at);
    if (up === at) break;
    at = up;
  }
  return undefined;
};

export const withBuiltinCompat = (providerId, config, getBuiltinModel) => {
  if (!getBuiltinModel || !Array.isArray(config?.models)) return config;
  const models = config.models.map((model) => {
    let builtin;
    try {
      builtin = getBuiltinModel(providerId, model.id);
    } catch {
      builtin = undefined;
    }
    if (
      !builtin?.compat ||
      typeof builtin.compat !== 'object' ||
      builtin.provider !== providerId ||
      builtin.id !== model.id ||
      builtin.api !== model.api
    ) {
      return model;
    }
    const ours = model.compat && typeof model.compat === 'object' ? model.compat : {};
    return { ...model, compat: { ...builtin.compat, ...ours } };
  });
  return { ...config, models };
};

export default async function (pi) {
  if (process.env.MEH_PROVIDER) {
    const { id, config } = JSON.parse(readFileSync(process.env.MEH_PROVIDER, 'utf8'));
    delete process.env.MEH_PROVIDER;
    const getBuiltinModel = await builtinModelOf();
    pi.registerProvider(id, withBuiltinCompat(id, config, getBuiltinModel));
  }
  let waiting = null;
  let is_handed_on = false;
  let landed = null;
  let is_running = false;
  let step = { is: 0, ends: () => {} };
  const tell = (ctx, what) => ctx.ui.notify("meh:" + JSON.stringify(what));
  const handsOn = () => {
    is_handed_on = true;
    const { text, images, names_a_skill } = waiting;
    const content = images.length ? [{ type: "text", text }, ...images] : text;
    pi.sendUserMessage(content, { deliverAs: "steer", expandPromptTemplates: names_a_skill });
  };
  pi.registerCommand("meh-say", {
    description: "",
    handler: async (args, ctx) => {
      const said = JSON.parse(args);
      if (waiting || said.begins === is_running) return tell(ctx, { refused: said.message });
      waiting = said;
      is_handed_on = false;
      tell(ctx, { took: said.message });
      if (said.begins) handsOn();
    },
  });
  pi.registerCommand("meh-take-back", {
    description: "",
    handler: async (args, ctx) => {
      const { key, is_lost } = JSON.parse(args);
      const left = is_lost || !is_handed_on ? (waiting?.message ?? null) : null;
      if (left) waiting = null;
      tell(ctx, { answers: key, left });
    },
  });
  pi.registerCommand("meh-go-on", {
    description: "",
    handler: async (args) => {
      if (Number(args) === step.is) step.ends();
    },
  });
  pi.on("agent_start", () => {
    is_running = true;
  });
  pi.on("turn_end", async (event, ctx) => {
    const is_over = () => ctx.signal?.aborted || event.message.stopReason === "error";
    if (is_over()) return;
    if (event.toolResults.length) {
      const may_go_on = new Promise((ends) => (step = { is: step.is + 1, ends }));
      ctx.signal?.addEventListener("abort", step.ends, { once: true });
      tell(ctx, { between_steps: step.is });
      await may_go_on;
    }
    if (!waiting || is_handed_on || is_over()) return;
    handsOn();
    while (waiting && !ctx.hasPendingMessages() && !is_over()) await new Promise((done) => setTimeout(done, 1));
  });
  pi.on("before_agent_start", (event, ctx) => {
    const root = ctx.cwd + "/";
    const options = event.systemPromptOptions;
    if (options?.contextFiles) options.contextFiles = options.contextFiles.filter((file) => file.path.startsWith(root));
  });
  pi.on("message_end", (event) => {
    if (event.message.role !== "user") return;
    landed = waiting?.message ?? null;
    waiting = null;
    pi.appendEntry("meh-message", { message: landed });
  });
  const saved = (_, ctx) => {
    if (landed) tell(ctx, { saved: landed });
    landed = null;
  };
  pi.on("context", saved);
  pi.on("agent_settled", (event, ctx) => {
    is_running = false;
    saved(event, ctx);
  });
}
