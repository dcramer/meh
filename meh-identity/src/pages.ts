import { createHash } from "node:crypto";
import { BESLEY, GEIST, KEY_PLATE, SENTRY_PLATE } from "./page_assets.ts";

const STYLE = `
@font-face { font-family: Besley; font-weight: 800; src: url(data:font/woff2;base64,${BESLEY}); }
@font-face { font-family: Geist; src: url(data:font/woff2;base64,${GEIST}); }
:root { color-scheme: light dark; --band: #f0b341; --on-band: #1b1c1e; --quiet: #33291a; --button: #1b1c1e; --on-button: #fff4dc; }
* { box-sizing: border-box; }
body { margin: 0; background: var(--band); color: var(--on-band); font: 18px/1.5 Geist, system-ui, sans-serif; }
main { min-height: 100vh; min-height: 100svh; padding: 40px 24px; display: flex; overflow: hidden; flex-direction: column; align-items: center; justify-content: center; gap: 40px; text-align: center; }
svg { display: block; width: min(100%, 720px); max-height: 44vh; overflow: visible; stroke-linejoin: round; stroke-linecap: round; }
.night { display: none; }
.words { width: 100%; max-width: 480px; }
h1 { margin: 0; font: 800 clamp(32px, 4.4vw, 52px)/1.05 Besley, Georgia, serif; letter-spacing: -.03em; text-wrap: balance; }
p { margin: 14px 0 0; text-wrap: balance; overflow-wrap: anywhere; }
.quiet { color: var(--quiet); font-size: 15px; }
.button { display: inline-block; margin: 24px 0 6px; padding: 14px 28px; border-radius: 12px; background: var(--button); color: var(--on-button); text-decoration: none; }
.button:hover { background-image: linear-gradient(rgb(128 128 128 / .19) 0 0); }
.button:focus-visible { outline: 3px solid var(--on-band); outline-offset: 3px; }
@media (max-height: 560px) and (min-width: 740px) { main { flex-direction: row; text-align: left; } svg { width: 46%; max-height: 80vh; } }
@media (prefers-color-scheme: dark) {
  :root { --band: #161719; --on-band: #eceae6; --quiet: #aaa9a7; --button: #f0b341; --on-button: #161719; }
  .day { display: none; }
  .night { display: inline; }
}
`;
const FACE = "M0 79.75A79.75 79.75 0 0 1 159.5 79.75A79.75 79.75 0 0 1 0 79.75ZM32.0945 62.7302L70.997 62.7302A7.2942 7.2942 0 0 1 70.997 77.3186L64.1797 77.3186A14.5884 14.5884 0 0 1 38.9118 77.3186L32.0945 77.3186A7.2942 7.2942 0 0 1 32.0945 62.7302ZM88.503 62.7302L127.4055 62.7302A7.2942 7.2942 0 0 1 127.4055 77.3186L120.5882 77.3186A14.5884 14.5884 0 0 1 95.3203 77.3186L88.503 77.3186A7.2942 7.2942 0 0 1 88.503 62.7302ZM57.3811 107.468L102.1189 107.468A7.2942 7.2942 0 0 1 102.1189 122.0564L57.3811 122.0564A7.2942 7.2942 0 0 1 57.3811 107.468Z";
const ICON = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 159.5 159.5"><style>path{fill:#1b1c1e}@media(prefers-color-scheme:dark){path{fill:#eceae6}}</style><path fill-rule="evenodd" d="${FACE}"/></svg>`)}`;
const STYLE_HASH = createHash("sha256").update(STYLE).digest("base64");

export const SECURITY_HEADERS = {
  "Cache-Control": "no-store",
  "Content-Security-Policy": `default-src 'none'; style-src 'sha256-${STYLE_HASH}'; font-src data:; img-src data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`,
  "Referrer-Policy": "no-referrer",
  "X-Content-Type-Options": "nosniff",
  "X-Robots-Tag": "noindex, nofollow",
  "Strict-Transport-Security": "max-age=31536000",
};

const ESCAPED: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
const escape = (text: string): string => text.replace(/[&<>"']/g, (letter) => ESCAPED[letter]!);

interface Page {
  title: string;
  heading: string;
  plate: string;
  body: string;
  status: number;
}

function page({ title, heading, plate, body, status }: Page): Response {
  const html = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="theme-color" content="#f0b341" media="(prefers-color-scheme: light)"><meta name="theme-color" content="#161719" media="(prefers-color-scheme: dark)"><title>${escape(title)}</title><link rel="icon" href="${ICON}"><style>${STYLE}</style></head><body><main>${plate}<div class="words"><h1>${escape(heading)}</h1>${body}</div></main></body></html>`;
  return new Response(html, { status, headers: { ...SECURITY_HEADERS, "Content-Type": "text/html; charset=utf-8" } });
}

export const signInPage = (host: string, gitHubUrl: string): Response =>
  page({
    title: `Sign in to ${host}`,
    heading: "Sign in",
    plate: KEY_PLATE,
    body: `<p>meh needs this to use ${escape(host)} for you.</p><a class="button" href="${escape(gitHubUrl)}">Continue with GitHub</a><p class="quiet">We only see your public GitHub profile. If you didn’t start this in meh, close this page.</p>`,
    status: 200,
  });

export const messagePage = (title: string, text: string, status: number): Response => page({ title, heading: title, plate: SENTRY_PLATE, body: `<p>${escape(text)}</p>`, status });
