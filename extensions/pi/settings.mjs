import { existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const WORD = 'MEH_WORD';
const PROVIDER_FILE = 'MEH_PROVIDER';
const NO_COST = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
const DEFAULT_CONTEXT = 128_000;
const DEFAULT_MAX_TOKENS = 16_384;
const APIS = { messages: 'anthropic-messages', responses: 'openai-responses', chat_completions: 'openai-completions', pi_messages: 'pi-messages' };
const OPENROUTER_APIS = ['messages', 'chat_completions', 'responses', 'pi_messages'];
export const EFFORTS = ['minimal', 'low', 'medium', 'high', 'xhigh', 'max'];
export const DIRECT_MCP_SERVERS = ['meh', 'meh_spaces', 'meh_automations'];

export const providerIdOf = (provider) => provider?.id || 'meh';

export const apiOf = (model, provider) =>
  (provider.id === 'openrouter' ? OPENROUTER_APIS : Object.keys(APIS)).find((api) => model.apis.includes(api) && provider.apis[api]);

const MAKER = 'anthropic';
const makerOf = (model) => model.maker ?? model.id.split('/')[0];

const whatPiWouldGuess = (model, api) => {
  if (api === 'chat_completions') return { compat: { supportsStore: false, maxTokensField: 'max_tokens' } };
  if (api === 'messages' && makerOf(model) !== MAKER) return { compat: { allowEmptySignature: true } };
  return {};
};

export const contextOf = (model) => (Number.isSafeInteger(model.context) && model.context > 0 ? model.context : DEFAULT_CONTEXT);

const asPiWants = (model, api, address) => ({
  id: model.id,
  name: model.name,
  api: APIS[api],
  baseUrl: address,
  reasoning: Boolean(model.always_thinks || model.efforts?.length > 0),
  thinkingLevelMap: {
    ...(model.always_thinks ? { off: null } : {}),
    ...Object.fromEntries(EFFORTS.map((effort) => [effort, model.efforts?.includes(effort) ? effort : null])),
  },
  input: model.sees_images ? ['text', 'image'] : ['text'],
  cost: NO_COST,
  contextWindow: contextOf(model),
  maxTokens: model.longest_answer > 0 ? model.longest_answer : DEFAULT_MAX_TOKENS,
  ...whatPiWouldGuess(model, api),
});

export const environmentFor = (provider, providerFile) => {
  const { [WORD]: _, [PROVIDER_FILE]: __, ...environment } = process.env;
  return {
    ...environment,
    PI_OFFLINE: '1',
    ...(provider ? { [WORD]: provider.word } : {}),
    ...(providerFile ? { [PROVIDER_FILE]: providerFile } : {}),
  };
};

const runningIn = (keepsIn, session) => join(keepsIn, 'running', session);

export const settingsFor = (session, { keeps_in: keepsIn, provider, servers = [] }, { registerInExtension = false } = {}) => {
  const at = runningIn(keepsIn, session);
  rmSync(at, { recursive: true, force: true });
  mkdirSync(at, { recursive: true, mode: 0o700 });
  const write = (name, what) => writeFileSync(join(at, name), JSON.stringify(what), { mode: 0o600 });
  const models = (provider?.models ?? []).flatMap((model) => {
    const api = apiOf(model, provider);
    return api ? [asPiWants(model, api, provider.apis[api])] : [];
  });
  const config = provider ? { name: provider.name, apiKey: `$${WORD}`, authHeader: true, models } : null;
  if (registerInExtension) {
    if (config) write('provider.json', { id: providerIdOf(provider), config });
    write('models.json', { providers: {} });
  } else {
    write('models.json', { providers: config ? { meh: config } : {} });
  }
  const direct = new Set(DIRECT_MCP_SERVERS);
  const one = ({ name, command, args, environment }) => [
    name,
    { command, args, env: environment, exposure: direct.has(name) ? 'direct' : 'deferred' },
  ];
  write('mcp.json', { mcpServers: Object.fromEntries(servers.map(one)) });
  write('settings.json', { enableInstallTelemetry: false });
  return at;
};

const ID = /^[0-9a-f-]{36}$/;

export const sessionsIn = (keepsIn) => {
  const at = join(keepsIn, 'sessions');
  mkdirSync(at, { recursive: true, mode: 0o700 });
  return at;
};

const recordsOf = (keepsIn, session) => {
  if (!ID.test(session)) return [];
  const at = sessionsIn(keepsIn);
  const all = readdirSync(at, { recursive: true });
  return all.filter((name) => name.endsWith(`_${session}.jsonl`)).map((name) => join(at, name));
};

export const fileOf = (keepsIn, session) => recordsOf(keepsIn, session)[0] ?? null;

export const filesOf = (keepsIn, session) => ({
  records: recordsOf(keepsIn, session),
  leftovers: ID.test(session) ? [runningIn(keepsIn, session)].filter((path) => existsSync(path)) : [],
});
