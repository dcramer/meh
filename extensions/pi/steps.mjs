const KINDS = { read: 'read', ls: 'read', edit: 'edit', write: 'edit', bash: 'run', grep: 'search', find: 'search', tool_search: 'search' };

const countOf = (text) => (text ? text.replace(/\n$/, '').split('\n').length : 0);

const changes = (tool, args, result) => {
  if (tool === 'write') return [{ path: args.path, added: countOf(args.content), removed: 0 }];
  if (tool !== 'edit') return [];
  const lines = (result?.details?.diff ?? '').split('\n');
  const starting = (sign) => lines.filter((line) => line.startsWith(sign)).length;
  return [{ path: args.path, added: starting('+'), removed: starting('-') }];
};

const piPrefixOf = (server) => `mcp__${server.replace(/[^A-Za-z0-9_]/g, '_')}__`;

const configuredNameOf = (tool, servers, details) => {
  if (!tool.startsWith('mcp__')) return tool;
  if (details?.server && details.tool) return `${details.server}.${details.tool}`;
  const [server, ...others] = servers.filter((name) => tool.startsWith(piPrefixOf(name)));
  return server === undefined || others.length ? tool : `${server}.${tool.slice(piPrefixOf(server).length)}`;
};

export const stepOf = ({ toolCallId, toolName, args = {}, result, isError }, status, servers) => {
  const name = configuredNameOf(toolName, servers, result?.details);
  return {
    id: toolCallId,
    kind: KINDS[toolName] ?? 'other',
    subject: String(args.command ?? args.path ?? args.pattern ?? args.query ?? name),
    status: isError ? 'failed' : status,
    files: status === 'done' && !isError ? changes(toolName, args, result) : [],
    result: (result?.content ?? []).flatMap((part) => {
      if (part.type === 'text') return [{ type: 'text', text: part.text }];
      if (part.type === 'image') return [{ type: 'image', mime: part.mimeType, data: { base64: part.data } }];
      return [];
    }),
    ...(toolName in KINDS ? {} : { tool: name, ...(args && typeof args === 'object' ? { input: args } : {}) }),
  };
};
