// The Content-Security-Policy the host sends with an app's frame (IA5). It has to be a
// header on another origin's response: a frame made from a string would inherit the
// page's own policy, and then either the app couldn't run or the page would be open.

/** The host sends this with every frame. `domains` is the block's, or empty for plain HTML. */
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

/** A server writes these, so anything that isn't plainly a secure address is dropped. */
export function isDomain(domain: string): boolean {
  return /^(?:https|wss):\/\/(?:\*\.)?[a-z0-9-]+(?:\.[a-z0-9-]+)+(?::\d{1,5})?$/i.test(domain);
}
