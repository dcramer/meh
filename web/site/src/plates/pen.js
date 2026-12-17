const tenths = (n) => Math.round(n * 10);
const short = (n) => String(tenths(n) / 10);
const step = (n) => String(n / 10).replace(/^(-?)0\./, "$1.");

let clips = 0;

export function pen(ground) {
  const out = [];
  const saved = [];
  let shift = [0, 0];
  let path = "";
  let depth = 0;
  let last;
  let at = [0, 0];

  const add = (attributes, d) => {
    if (last?.attributes === attributes) last.d += d;
    else out.push((last = { attributes, d }));
  };
  const point = (x, y) => {
    at = [tenths(x + shift[0]), tenths(y + shift[1])];
    return `${at[0] / 10} ${at[1] / 10}`;
  };
  const onward = (x, y) => {
    const [fromX, fromY] = at;
    at = [tenths(x + shift[0]), tenths(y + shift[1])];
    const down = step(at[1] - fromY);
    return `${step(at[0] - fromX)}${down.startsWith("-") ? "" : " "}${down}`;
  };

  const c = {
    beginPath: () => (path = ""),
    moveTo: (x, y) => (path += `M${point(x, y)}`),
    lineTo: (x, y) => (path += `l${onward(x, y)}`),
    closePath: () => (path += "Z"),
    arc: (x, y, r) => c.ellipse(x, y, r, r),
    ellipse(x, y, rx, ry, from = 0, to = 2 * Math.PI) {
      const on = (angle) => point(x + Math.cos(angle) * rx, y + Math.sin(angle) * ry);
      const half = (from + to) / 2;
      path += [half, to].reduce((d, angle) => `${d}A${short(rx)} ${short(ry)} 0 0 1 ${on(angle)}`, `M${on(from)}`);
    },
    fill() {
      if (c.fillStyle === ground) last = undefined;
      add(`fill="${c.fillStyle}"`, path);
    },
    stroke: () => add(`fill="none" stroke="${c.strokeStyle}" stroke-width="${short(c.lineWidth)}"`, path),
    save: () => saved.push([shift, depth]),
    translate: (x, y) => (shift = [shift[0] + x, shift[1] + y]),
    clip() {
      const id = `plate-${(clips += 1)}`;
      out.push(`<clipPath id="${id}"><path d="${path}"/></clipPath><g clip-path="url(#${id})">`);
      [last, depth] = [undefined, depth + 1];
    },
    restore() {
      const [before, was] = saved.pop();
      for (; depth > was; depth -= 1) [last] = [undefined, out.push("</g>")];
      shift = before;
    },
    svg: () => out.map((it) => (typeof it === "string" ? it : `<path ${it.attributes} d="${it.d}"/>`)).join(""),
  };
  return c;
}
