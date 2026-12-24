import type { Hosts } from "./proto.ts";

export function framePolicy({ asks, loads }: Hosts): string {
  const allowed = (domains: readonly string[]) => domains.filter(isDomain).join(" ");
  const also = allowed(loads) && ` ${allowed(loads)}`;
  return [
    "default-src 'none'",
    `script-src 'unsafe-inline'${also}`,
    `style-src 'unsafe-inline'${also}`,
    `img-src data: blob:${also}`,
    `media-src data: blob:${also}`,
    `font-src data:${also}`,
    `connect-src ${allowed(asks) || "'none'"}`,
    "frame-src 'none'",
    "form-action 'none'",
    "base-uri 'none'",
    "sandbox allow-scripts allow-forms",
  ].join("; ");
}

export function isDomain(domain: string): boolean {
  return /^(?:https|wss):\/\/(?:\*\.)?(?:[a-z0-9-]+\.)+(?!(?:localhost|local|internal)(?::|$))[a-z-][a-z0-9-]*(?::\d{1,5})?$/i.test(domain);
}
