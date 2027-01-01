import { createHash } from "node:crypto";

const STYLE = `
:root { color-scheme: dark light; --ink: #141517; --line: #37383b; --pop: #1e1f21; --text: #f1efeb; --quiet: #aaa9a7; --main: #c4c3c0; --focus: #bbdbe4; }
@media (prefers-color-scheme: light) { :root { --ink: #f6f4f0; --line: #cccac6; --pop: #fefdfd; --text: #1b1c1e; --quiet: #535454; --main: #3a3b3c; --focus: #1b5a70; } }
* { box-sizing: border-box; }
body { margin: 0; min-height: 100vh; min-height: 100dvh; display: grid; place-items: center; padding: 24px; background: var(--ink); color: var(--text); font: 15px/1.6 Geist, system-ui, sans-serif; }
main { width: 100%; max-width: 400px; padding: 28px; background: var(--pop); border: 1px solid var(--line); border-radius: 14px; }
svg { display: block; width: 40px; height: 40px; }
h1 { overflow-wrap: anywhere; margin: 20px 0 8px; font-size: 20px; line-height: 1.3; font-weight: 600; }
p { margin: 0 0 8px; }
.quiet { color: var(--quiet); font-size: 13px; }
a.button { display: block; margin: 20px 0 16px; padding: 10px 16px; border-radius: 8px; background: var(--main); color: var(--ink); text-align: center; text-decoration: none; font-weight: 600; }
a.button:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
`;
const FACE =
  '<svg viewBox="0 0 159.5 159.5" role="img" aria-label="meh"><path fill="currentColor" fill-rule="evenodd" d="M0 79.75A79.75 79.75 0 0 1 159.5 79.75A79.75 79.75 0 0 1 0 79.75ZM32.0945 62.7302L70.997 62.7302A7.2942 7.2942 0 0 1 70.997 77.3186L64.1797 77.3186A14.5884 14.5884 0 0 1 38.9118 77.3186L32.0945 77.3186A7.2942 7.2942 0 0 1 32.0945 62.7302ZM88.503 62.7302L127.4055 62.7302A7.2942 7.2942 0 0 1 127.4055 77.3186L120.5882 77.3186A14.5884 14.5884 0 0 1 95.3203 77.3186L88.503 77.3186A7.2942 7.2942 0 0 1 88.503 62.7302ZM57.3811 107.468L102.1189 107.468A7.2942 7.2942 0 0 1 102.1189 122.0564L57.3811 122.0564A7.2942 7.2942 0 0 1 57.3811 107.468Z"/></svg>';
const STYLE_HASH = createHash("sha256").update(STYLE).digest("base64");

export const SECURITY_HEADERS = {
  "Cache-Control": "no-store",
  "Content-Security-Policy": `default-src 'none'; style-src 'sha256-${STYLE_HASH}'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`,
  "Referrer-Policy": "no-referrer",
  "X-Content-Type-Options": "nosniff",
  "X-Robots-Tag": "noindex, nofollow",
  "Strict-Transport-Security": "max-age=31536000",
};

const ESCAPED: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
const escape = (text: string): string => text.replace(/[&<>"']/g, (letter) => ESCAPED[letter]!);

function page(title: string, body: string, status: number): Response {
  const html = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${escape(title)}</title><style>${STYLE}</style></head><body><main>${FACE}<h1>${escape(title)}</h1>${body}</main></body></html>`;
  return new Response(html, { status, headers: { ...SECURITY_HEADERS, "Content-Type": "text/html; charset=utf-8" } });
}

export const signInPage = (host: string, gitHubUrl: string): Response =>
  page(
    `Sign in to ${host}`,
    `<p>Then meh on this computer can use it as you.</p><a class="button" href="${escape(gitHubUrl)}">Continue with GitHub</a><p class="quiet">We only see your public GitHub profile. If you didn’t start this in meh, close this page.</p>`,
    200,
  );

export const messagePage = (title: string, text: string, status: number): Response => page(title, `<p>${escape(text)}</p>`, status);
