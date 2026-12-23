import { says } from './openrouter.mjs';

export const hosts = () => ['opencode.ai'];

const USED = Number(process.env.LOOK_USED ?? 18);
const HOUR = 3_600_000;

const LIST = `
  deepseek-v4.1-flash | DeepSeek V4.1 Flash 1214 | chat-completions | low high max | featured
  glm-5.3 | GLM-5.3 | chat-completions | low high max | featured
  gpt-6-luna | GPT-6 Luna | responses | none low medium high xhigh max | featured
  claude-haiku-5-5 | Claude Haiku 5.5 | messages | low medium high xhigh max | featured
  kimi-k3.1-pro | Kimi K3.1 Pro | chat-completions | low high max | featured
  grok-4.7 | Grok 4.7 | responses | low medium high xhigh |
  gpt-5.6-luna | GPT-5.6 Luna | responses | none low medium high xhigh max |
  minimax-m3 | MiniMax-M3 | messages | |
  qwen3.8-max | Qwen3.8 Max | messages | low medium xhigh |
  qwen4-max | Qwen4 Max | messages | low high xhigh |
  glm-5.4 | GLM-5.4 | chat-completions | low high max |
  iceman-contributor-free | Iceman Contributor Free | chat-completions | | trains
  qwen3-embedding-8b | Qwen3 Embedding 8B | embeddings | |
`;

const models = LIST.trim().split('\n').map((line, at) => {
  const [id, name, api, efforts, says] = line.split('|').map((part) => part.trim());
  const day = new Date(Date.now() - at * 9 * 24 * HOUR).toISOString().slice(0, 10);
  return {
    id,
    name,
    type: api === 'embeddings' ? 'embedding' : 'chat',
    description: `${name}, or so it says.`,
    release_date: day,
    modalities: { input: ['text'], output: ['text'] },
    capabilities: { tools: { supported: true }, reasoning: { supported: efforts !== '', effort: efforts ? efforts.split(' ') : undefined } },
    limit: { context: 1_000_000, output: 128_000 },
    cost: { text: { input: { price: 0.4 }, output: { price: 1.6 } } },
    api: { [api]: { base_url: `https://opencode.ai/inference/go/${api === 'messages' ? 'anthropic/v1' : 'openai/v1'}` } },
    recommended_api: api,
    go: { training: says === 'trains', featured: says === 'featured' },
  };
});

const answer = (status, body) => ({ status, body });
const spent = (percent, hours) => ({ status: 'ok', percent, resetsAt: new Date(Date.now() + hours * HOUR).toISOString() });

export function answers({ pathname }, key = '', body = '') {
  const asked = pathname.replace('/inference/go', '');
  if (asked === '/v1/models') return answer(200, { object: 'list', data: models });
  if (!key.startsWith('Bearer sk-')) return answer(401, { error: { message: 'Invalid API key' } });
  if (asked === '/v1/usage') return answer(200, { usage: { rolling: spent(USED, 3), weekly: spent(41, 80), monthly: spent(27, 400) } });
  if (asked !== '/anthropic/v1/messages') return answer(404, {});
  const { model } = JSON.parse(body);
  return { status: 200, stream: says(model, `Hello from ${model}, or so it says.`) };
}
