const KINDS = { read: 'read', ls: 'read', edit: 'edit', write: 'edit', bash: 'run', grep: 'search', find: 'search', tool_search: 'search' };

const countOf = (text) => (text ? text.replace(/\n$/, '').split('\n').length : 0);

const changes = (tool, args, result) => {
  if (tool === 'write') return [{ path: args.path, added: countOf(args.content), removed: 0 }];
  if (tool !== 'edit') return [];
  const lines = (result?.details?.diff ?? '').split('\n');
  const starting = (sign) => lines.filter((line) => line.startsWith(sign)).length;
  return [{ path: args.path, added: starting('+'), removed: starting('-') }];
};

const named = (tool) => /^mcp__(.+?)__(.+)$/.exec(tool)?.slice(1).join('.') ?? tool;

export const stepOf = ({ toolCallId, toolName, args = {}, result, isError }, status) => ({
  id: toolCallId,
  kind: KINDS[toolName] ?? 'other',
  subject: String(args.command ?? args.path ?? args.pattern ?? args.query ?? named(toolName)),
  status: isError ? 'failed' : status,
  files: status === 'done' && !isError ? changes(toolName, args, result) : [],
  result: (result?.content ?? []).flatMap((part) => {
    if (part.type === 'text') return [{ type: 'text', text: part.text }];
    if (part.type === 'image') return [{ type: 'image', mime: part.mimeType, data: { base64: part.data } }];
    return [];
  }),
  ...(toolName in KINDS ? {} : { tool: named(toolName) }),
});
