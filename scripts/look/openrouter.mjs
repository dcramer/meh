const HOST = 'openrouter.ai';
export const hosts = () => [HOST];

const LEFT = process.env.LOOK_CREDIT === undefined ? 38.2 : process.env.LOOK_CREDIT === 'unknown' ? null : Number(process.env.LOOK_CREDIT);

const LIST = `
  anthropic/claude-opus-5.6 | Anthropic: Claude Opus 5.6 | 3 | 4 | 20
  anthropic/claude-sonnet-5.6 | Anthropic: Claude Sonnet 5.6 | 3 | 2 | 10
  deepseek/deepseek-v4.1-flash-1214 | DeepSeek: DeepSeek V4.1 Flash 1214 | 10 | 0.034 | 0.46
  deepseek/deepseek-v4.1-flash-1214:tee | DeepSeek: DeepSeek V4.1 Flash 1214 (TEE) | 10 | 0.55 | 1.4
  openai/gpt-6.3-astra | OpenAI: GPT-6.3 Astra | 13 | 8 | 40
  openai/gpt-6.2-astra-pro | OpenAI: GPT-6.2 Astra Pro | 37 | 8 | 40
  openai/gpt-6.2-astra | OpenAI: GPT-6.2 Astra | 37 | 8 | 40
  openai/gpt-6.2-sol-pro | OpenAI: GPT-6.2 Sol Pro | 37 | 2 | 10
  openai/gpt-6.2-sol | OpenAI: GPT-6.2 Sol | 37 | 2 | 10
  anthropic/claude-fable-5.2 | Anthropic: Claude Fable 5.2 | 44 | 8 | 40
  anthropic/claude-mythos-5.2 | Anthropic: Claude Mythos 5.2 | 45 | 8 | 40
  openai/gpt-5.6-cyber | OpenAI: GPT-5.6 Cyber | 56 | 12.5 | 75
  anthropic/claude-mythos-5 | Anthropic: Claude Mythos 5 | 56 | 10 | 50
  anthropic/claude-mythos-5.1 | Anthropic: Claude Mythos 5.1 | 56 | 10 | 50
  openai/gpt-6.1-terra-pro | OpenAI: GPT-6.1 Terra Pro | 59 | 1 | 5
  openai/gpt-6.1-terra | OpenAI: GPT-6.1 Terra | 59 | 1 | 5
  anthropic/claude-haiku-5.5 | Anthropic: Claude Haiku 5.5 | 77 | 0.1 | 0.5
  openai/gpt-6.1-sol-pro | OpenAI: GPT-6.1 Sol Pro | 86 | 2 | 10
  openai/gpt-6.1-sol | OpenAI: GPT-6.1 Sol | 86 | 2 | 10
  anthropic/claude-sonnet-5.5 | Anthropic: Claude Sonnet 5.5 | 87 | 2 | 10
  openai/gpt-6-luna-pro | OpenAI: GPT-6 Luna Pro | 93 | 0.1 | 0.5
  openai/gpt-6-luna | OpenAI: GPT-6 Luna | 93 | 0.1 | 0.5
  openai/gpt-6-sol-pro | OpenAI: GPT-6 Sol Pro | 93 | 2 | 10
  openai/gpt-6-sol | OpenAI: GPT-6 Sol | 93 | 2 | 10
  anthropic/claude-opus-5.5 | Anthropic: Claude Opus 5.5 | 93 | 4 | 20
  openai/gpt-6-astra | OpenAI: GPT-6 Astra | 110 | 10 | 50
  openai/gpt-6-astra-pro | OpenAI: GPT-6 Astra Pro | 110 | 10 | 50
  anthropic/claude-fable-5.1 | Anthropic: Claude Fable 5.1 | 114 | 10 | 50
  anthropic/claude-opus-5 | Anthropic: Claude Opus 5 | 153 | 5 | 25
  openai/gpt-5.6-luna-pro | OpenAI: GPT-5.6 Luna Pro | 168 | 0.2 | 1.2
  openai/gpt-5.6-luna | OpenAI: GPT-5.6 Luna | 168 | 0.2 | 1.2
  openai/gpt-5.6-terra-pro | OpenAI: GPT-5.6 Terra Pro | 168 | 2 | 12
  openai/gpt-5.6-terra | OpenAI: GPT-5.6 Terra | 168 | 2 | 12
  openai/gpt-5.6-sol-pro | OpenAI: GPT-5.6 Sol Pro | 168 | 5 | 30
  openai/gpt-5.6-sol | OpenAI: GPT-5.6 Sol | 168 | 5 | 30
  anthropic/claude-sonnet-5 | Anthropic: Claude Sonnet 5 | 177 | 2 | 10
  anthropic/claude-fable-5 | Anthropic: Claude Fable 5 | 198 | 10 | 50
  anthropic/claude-opus-4.8 | Anthropic: Claude Opus 4.8 | 211 | 5 | 25
  openai/gpt-chat-latest | OpenAI: GPT Chat Latest | 233 | 5 | 30
  openai/gpt-5.5-pro | OpenAI: GPT-5.5 Pro | 244 | 30 | 180
  openai/gpt-5.5 | OpenAI: GPT-5.5 | 244 | 5 | 30
  anthropic/claude-opus-4.7 | Anthropic: Claude Opus 4.7 | 252 | 5 | 25
  openai/gpt-5.4-nano | OpenAI: GPT-5.4 Nano | 282 | 0.2 | 1.25
  anthropic/claude-sonnet-4.6 | Anthropic: Claude Sonnet 4.6 | 310 | 3 | 15
  anthropic/claude-opus-4.6 | Anthropic: Claude Opus 4.6 | 323 | 5 | 25
`;

const EFFORTS = ['max', 'xhigh', 'high', 'medium', 'low'];
const ENDPOINTS = ['/api/v1/chat/completions', '/api/v1/messages', '/api/v1/responses'];
const a_token = (usd) => String(Number(usd) / 1e6);

const models = LIST.trim().split('\n').map((line) => {
  const [id, name, days, prompt, completion] = line.split(' | ').map((part) => part.trim());
  return {
    id,
    name,
    created: Math.floor(Date.now() / 1000) - days * 86400,
    description: `${name.split(': ')[1]}, or so it says.`,
    architecture: { output_modalities: ['text'] },
    pricing: { prompt: a_token(prompt), completion: a_token(completion) },
    supported_parameters: ['tools', 'reasoning'],
    endpoints: ENDPOINTS,
    reasoning: { supported_efforts: EFFORTS, default_effort: 'medium' },
  };
});

const answer = (status, body) => ({ status, body });

export const says = (model, text) => {
  const usage = { input_tokens: 900, output_tokens: 40 };
  const all = [
    { type: 'message_start', message: { id: 'msg_1', type: 'message', role: 'assistant', model, content: [], usage } },
    { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } },
    { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } },
    { type: 'content_block_stop', index: 0 },
    { type: 'message_delta', delta: { stop_reason: 'end_turn' }, usage },
    { type: 'message_stop' },
  ];
  return all.map((event) => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join('');
};

export async function answers({ pathname }, key = '', body = '') {
  if (pathname === '/api/v1/models') {
    if (key.includes('slow')) await new Promise((done) => setTimeout(done, 8000));
    return key.includes('empty') ? answer(500, {}) : answer(200, { data: models });
  }
  if (!key.startsWith('Bearer sk-or-')) return answer(401, { error: { message: 'No auth credentials found' } });
  if (pathname === '/api/v1/messages') {
    const { model } = JSON.parse(body);
    return { status: 200, stream: says(model, `Hello from ${model}, or so it says.`) };
  }
  return pathname === '/api/v1/key' ? answer(200, { data: { limit_remaining: LEFT } }) : answer(404, {});
}
