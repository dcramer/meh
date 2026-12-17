const link = (rel, href, more) => ({ tag: "link", attrs: { rel, href, ...more } });
const meta = (property, content) => ({ tag: "meta", attrs: { property, content } });

export const icons = [
  link("icon", "/favicon.ico", { sizes: "16x16 32x32 48x48" }),
  link("icon", "/favicon.svg", { type: "image/svg+xml", sizes: "any" }),
  link("apple-touch-icon", "/apple-touch-icon.png"),
  link("manifest", "/site.webmanifest"),
];

export const sharing = [
  meta("og:image", "https://meh.tools/share.png"),
  meta("og:image:width", "1200"),
  meta("og:image:height", "630"),
  meta("og:image:alt", "The word meh, beside a moon with a bored face."),
];
