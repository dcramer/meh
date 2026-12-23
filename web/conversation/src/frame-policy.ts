export function framePolicy(domains: readonly string[]): string {
  const allowed = domains.filter(isDomain).join(" ");
  const also = allowed && ` ${allowed}`;
  return [
    "default-src 'none'",
    `script-src 'unsafe-inline'${also}`,
    `style-src 'unsafe-inline'${also}`,
    `img-src data: blob:${also}`,
    `media-src data: blob:${also}`,
    `font-src data:${also}`,
    `connect-src ${allowed || "'none'"}`,
    "frame-src 'none'",
    "form-action 'none'",
    "base-uri 'none'",
    "sandbox allow-scripts allow-forms",
  ].join("; ");
}

export function isDomain(domain: string): boolean {
  return /^(?:https|wss):\/\/(?:\*\.)?(?:[a-z0-9-]+\.)+(?!(?:localhost|local|internal)(?::|$))[a-z-][a-z0-9-]*(?::\d{1,5})?$/i.test(domain);
}
