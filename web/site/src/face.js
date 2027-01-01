const EYE = { x: 0.33, y: -0.12, wide: 0.165, tall: 0.115 };
const CRATERS = [
  [-0.42, -0.62, 0.085], [-0.2, -0.76, 0.045], [0.5, -0.55, 0.06], [-0.7, 0.18, 0.065],
  [0.58, 0.42, 0.08], [-0.46, 0.62, 0.055], [0.28, 0.8, 0.05], [0.1, -0.6, 0.03],
];
const LINES = 84;
const RELIEF = 0.16;
const BOW = 0.13;
const bow = (u, v) => BOW * Math.sqrt(Math.max(0, 1 - u * u - v * v));
const AHEAD = [0, 0.01];
const RAYS = { count: 28, straight: 1.5, wavy: 1.4 };

const sq = (n) => n * n;
const fade = (n) => (n > 9 ? 0 : Math.exp(-n));
const bump = (u, v, x, y, wide, tall) => fade(sq((u - x) / wide) + sq((v - y) / tall));
const ramp = (from, to, at) => {
  const t = Math.min(1, Math.max(0, (at - from) / (to - from)));
  return t * t * (3 - 2 * t);
};
const ball = (u, v) => 0.9 * Math.sqrt(Math.max(0.0004, 1 - u * u - v * v));
const mouth = (u) => 0.45 + 0.22 * u * u + 0.05 * u;
const lid = (u, open) => EYE.y + 0.012 - open * 0.075 + 0.12 * sq(Math.abs(u) - EYE.x) + (u < 0 ? -0.006 : 0.008);
const inEye = (u, v, more = 0) => 1 - sq((Math.abs(u) - EYE.x) / (EYE.wide + more)) - sq((v - EYE.y) / (EYE.tall + more));

function height(u, v, open, moon) {
  const a = Math.abs(u);
  let h = ball(u, v);

  const right = ramp(-0.12, 0.12, u);
  const brow = -0.303 - 0.057 * right + (a - 0.3) * (0.14 - 0.09 * right);
  h += 0.075 * bump(a, v, 0.32, brow, 0.2, 0.05) - 0.1 * bump(a, v, 0.3, -0.16, 0.17, 0.1);

  h += 0.155 * fade(sq(u / 0.074)) * ramp(-0.34, 0.1, v) * (1 - ramp(0.17, 0.25, v));
  h += 0.1 * bump(u, v, 0, 0.16, 0.078, 0.066) + 0.05 * bump(a, v, 0.082, 0.185, 0.038, 0.038);
  h -= 0.014 * bump(u, v, 0, 0.31, 0.028, 0.06);

  h += 0.08 * bump(a, v, 0.44, 0.17, 0.19, 0.16);
  const along = Math.min(1, Math.max(0, ((a - 0.13) * 0.14 + (v - 0.2) * 0.25) / (sq(0.14) + sq(0.25))));
  const off = sq(a - 0.13 - 0.14 * along - 0.03 * Math.sin(along * 3.1)) + sq(v - 0.2 - 0.25 * along);
  h -= 0.017 * fade(off / sq(0.024));

  const line = mouth(u);
  h += 0.03 * bump(u, v, 0, line - 0.04, 0.2, 0.03) + 0.045 * bump(u, v, 0, line + 0.045, 0.17, 0.036);
  h -= 0.03 * fade(sq((v - line) / 0.014)) * (1 - ramp(0.22, 0.31, a));
  h += 0.06 * bump(u, v, 0, 0.72, 0.15, 0.09) - 0.03 * bump(u, v, 0, 0.59, 0.15, 0.035);

  const eye = inEye(u, v);
  if (eye > 0) h += 0.07 * Math.sqrt(eye);
  const cover = inEye(u, v, 0.02);
  if (cover > 0 && v < lid(u, open)) h += 0.115 * ramp(-0.02, 0.85, cover);
  h += 0.04 * bump(a, v, 0.33, 0.045, 0.13, 0.03) - 0.03 * bump(a, v, 0.34, 0.095, 0.13, 0.016);

  if (moon) {
    for (const [x, y, size] of CRATERS) {
      if (Math.abs(u - x) > 2 * size || Math.abs(v - y) > 2 * size) continue;
      const d = Math.sqrt(sq(u - x) + sq(v - y)) / size;
      h += 0.27 * size * (fade(sq((d - 1) / 0.32)) - fade(sq(sq(d / 0.8))));
    }
  }
  return h;
}

const SEAS = [[-0.66, -0.2, 0.2, 0.3], [0.2, -0.62, 0.34, 0.15], [-0.3, -0.42, 0.24, 0.13], [0.62, -0.1, 0.16, 0.2], [-0.5, 0.42, 0.26, 0.2]];
const sea = (u, v) => SEAS.reduce((sum, [x, y, wide, tall]) => Math.max(sum, bump(u, v, x, y, wide, tall)), 0);

const LIGHTS = { moon: [-0.56, -0.33, 0.76], sun: [-0.34, -0.3, 0.89] };

function tone(u, v, open, surface, light, glow, shore = 0) {
  const [eu, ev] = [u > 0 ? -0.004 : 0.004, v > 0 ? -0.004 : 0.004];
  const h = surface(u, v, open);
  const du = (surface(u + eu, v, open) - h) / eu;
  const dv = (surface(u, v + ev, open) - h) / ev;
  let bright = Math.max(0, (light[2] - du * light[0] - dv * light[1]) / Math.sqrt(du * du + dv * dv + 1));
  const under = v - lid(u, open);
  if (surface.hasFace && under >= 0 && inEye(u, v) > 0) {
    const lit = ramp(-0.1, 0.2, u * light[0] + v * light[1] + ball(u, v) * light[2]);
    bright = Math.min(1, bright * 0.6 + 0.5 * lit) * (0.35 + 0.65 * ramp(0, 0.03, under));
  }
  if (glow) {
    bright *= 1 - shore;
    const lit = u * light[0] + v * light[1] + Math.sqrt(Math.max(0, 1 - u * u - v * v)) * light[2];
    const back = Math.max(0, (0.5 + du * 0.6 - dv * 0.15) / Math.sqrt(du * du + dv * dv + 1));
    bright = Math.max(bright, (0.31 + 0.1 * back) * (1 - ramp(-0.02, 0.2, lit)));
  }
  return { bright, relief: h - ball(u, v) };
}

const SURFACES = {
  sun: (u, v, open) => height(u, v, open, false),
  moon: (u, v, open) => height(u, v, open, true),
};
SURFACES.sun.hasFace = SURFACES.moon.hasFace = true;

export { ball };
export const banded = (u, v, open) => height(u, v, open, false) + 0.012 * Math.sin(v * 17 + 1.4 * Math.sin(u * 2));
export const plain = SURFACES.sun;
banded.hasFace = true;

export const weigh = (bright, isLit) =>
  Math.min(isLit ? 0.94 : 0.9, isLit ? Math.max(0, bright * 1.16 - 0.1) ** 1.25 : Math.max(0, (1 - bright) * 1.5 - 0.06) ** 0.85);

export function engraver(c, { kind, ground, ink, light = LIGHTS[kind], isLit = kind === "moon", surface = SURFACES[kind], fine = 3.6, step = 2.5, bold }) {
  const rays = bold?.rays ?? RAYS;
  const [dark, bright] = isLit ? [ground, ink] : [ink, ground];
  let r, lines, crossings;
  let gaze = AHEAD;
  let open = 0;

  function measure(radius) {
    r = radius;
    const gap = Math.max(fine, r / LINES) * (r > 150 ? 0.8 : 1);
    lines = [];
    for (let y = gap / 2 - r; y < r; y += gap) {
      const v = y / r;
      const half = r * Math.sqrt(1 - v * v);
      const points = [];
      for (let x = -half; x < half + step; x += step) {
        const u = Math.min(x, half) / r;
        const shore = isLit && r > 100 ? 0.15 * ramp(0.35, 0.75, sea(u, v)) : 0;
        points.push({ u, v, shore, bowed: bow(u, v) * r, ...tone(u, v, open, surface, light, isLit && r > 100, shore) });
      }
      lines.push({ y, gap, points });
    }
    crossings = !isLit && !bold && r > 150 ? crosshatch() : [];
  }

  function look(to, lids) {
    gaze = to;
    if (Math.abs(lids - open) < 0.004) return;
    open = lids;
    for (const { points } of lines) {
      if (Math.abs(points[0].v - EYE.y) > 0.15) continue;
      for (const point of points) {
        if (Math.abs(Math.abs(point.u) - EYE.x) < 0.2) Object.assign(point, tone(point.u, point.v, open, surface, light, isLit && r > 100, point.shore));
      }
    }
  }

  const path = (points) => points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
  const fill = (points, color) => {
    c.beginPath();
    path(points);
    c.closePath();
    c.fillStyle = color;
    c.fill();
  };
  const stroke = (points, color, width) => {
    c.beginPath();
    path(points);
    c.strokeStyle = color;
    c.lineWidth = width;
    c.stroke();
  };
  const tapered = (points, width, much) => {
    const [over, below] = [[], []];
    points.forEach(([x, y], i) => {
      const [a, b] = [points[Math.max(0, i - 1)], points[Math.min(points.length - 1, i + 1)]];
      const far = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
      const half = (width * much(i / (points.length - 1))) / 2;
      const [nx, ny] = [((b[1] - a[1]) / far) * half, (-(b[0] - a[0]) / far) * half];
      over.push([x + nx, y + ny]);
      below.push([x - nx, y - ny]);
    });
    return [...over, ...below.reverse()];
  };
  const taper = (points, color, width, much) => fill(tapered(points, width, much), color);
  const circle = (x, y, radius) => {
    c.beginPath();
    c.arc(x, y, radius, 0, 2 * Math.PI);
  };
  const isSeen = (u, v) => u * light[0] + v * light[1] + ball(u, v) * light[2] > 0.1;
  const at = (u, v) => [u * r, (v - RELIEF * (surface(u, v, open) - ball(u, v)) + bow(u, v)) * r];

  function face(x, y) {
    c.save();
    c.translate(x, y);
    if (kind === "sun") for (let i = 0; i < rays.count; i++) ray(i / rays.count, i % 2 === 1);
    circle(0, 0, r);
    c.fillStyle = ground;
    c.fill();
    c.save();
    if (bold) c.clip();
    c.beginPath();
    for (const line of lines) engrave(line);
    c.fillStyle = ink;
    c.fill();
    c.restore();
    c.beginPath();
    crossings.forEach(path);
    c.fillStyle = ink;
    c.fill();
    if (surface.hasFace) {
      for (const side of [-1, 1]) if (isSeen(side * EYE.x, EYE.y)) eye(side);
      if (isSeen(0, mouth(0))) lips();
    }
    circle(0, 0, r);
    c.strokeStyle = ink;
    c.lineWidth = bold ? r * bold.rim : Math.max(1.4, r / 210);
    c.stroke();
    if (!bold && !isLit && r > 100) {
      const ring = (radius, moved) => Array.from({ length: 181 }, (_, i) => {
        const angle = (i / 90) * Math.PI;
        return [moved + radius * Math.cos(angle), moved + radius * Math.sin(angle)];
      });
      fill([...ring(r, 0), ...ring(r * 0.997, -r * 0.006).reverse()], ink);
    }
    c.restore();
  }

  function engrave({ y, gap, points }) {
    let top = [];
    let bottom = [];
    const end = () => {
      if (top.length > 1) path([...top, ...bottom.reverse()]);
      [top, bottom] = [[], []];
    };
    const nth = Math.round((y / gap) * 2 + 999) % 4 < 2 ? 0 : 2;
    for (const [i, { u, bright, relief, bowed }] of points.entries()) {
      const half = (weigh(bright, isLit) * gap) / 2;
      if (half < 0.22) {
        end();
        if (r > 150 && half > (isLit ? 0.13 : 0.03) && i % 4 === nth) {
          const size = 0.3 + half * 1.6;
          const [x, across] = [u * r, y - relief * r * RELIEF + bowed];
          path([[x - size, across], [x, across - size], [x + size, across], [x, across + size]]);
        }
        continue;
      }
      const moved = y - relief * r * RELIEF + bowed;
      top.push([u * r, moved - half]);
      bottom.push([u * r, moved + half]);
    }
    end();
  }

  function crosshatch() {
    const runs = [];
    for (let k = 0.6; k < 0.985; k += 0.026) {
      let run = [];
      const end = () => {
        if (run.length > 4) runs.push(tapered(run, r / 190, (t) => Math.sin(Math.PI * t) ** 0.6));
        run = [];
      };
      for (let v = -0.9; v < 0.95; v += 0.012) {
        const u = k * Math.sqrt(1 - v * v);
        const dark = weigh(tone(u, v, open, surface, light, false).bright, false);
        if (dark > 0.5 + 0.12 * (Math.round(k / 0.026) % 2)) run.push(at(u, v));
        else end();
      }
      end();
    }
    return runs;
  }

  function smallEye(side) {
    const [x, y] = [side * EYE.x * r, EYE.y * r];
    const [wide, tall] = [0.19 * r, 0.12 * r];
    const swells = (least) => (t) => least + (1 - least) * Math.sin(Math.PI * t);
    const arc = (from, to, cx, cy, rx, ry) => Array.from({ length: 17 }, (_, i) => {
      const angle = from + ((to - from) * i) / 16;
      return [cx + rx * Math.cos(angle), cy + ry * Math.sin(angle)];
    });
    const lower = arc(0.1, Math.PI - 0.1, x, y, wide, tall);
    const brow = Array.from({ length: 9 }, (_, i) => [x + (i / 4 - 1) * 0.2 * r, y - 0.2 * r - 0.03 * r * Math.sin((i / 8) * Math.PI)]);
    taper(brow, dark, 0.05 * r, swells(0.4));
    if (open < -0.5) {
      fill(arc(0, 2 * Math.PI, x, y, wide * 0.95, tall * 0.9), bright);
      return taper(lower, dark, 0.06 * r, swells(0.4));
    }
    fill(arc(0.06, Math.PI - 0.06, x, y, wide, tall), bright);
    fill(arc(-0.1, Math.PI + 0.1, x + gaze[0] * r, y + 0.01 * r, 0.075 * r, 0.085 * r), dark);
    const lid = [[-1.08, 0.012], [-0.5, -0.012], [0, -0.018], [0.5, -0.012], [1.08, 0.012]];
    taper(lid.map(([across, lift]) => [x + wide * across, y + lift * r]), dark, 0.062 * r, swells(0.55));
    taper(lower, dark, 0.026 * r, () => 1);
  }

  function eye(side) {
    if (r < 60) return smallEye(side);
    const upper = [];
    const lower = [];
    for (let i = 0; i <= 24; i++) {
      const x = 0.162 * (i / 12 - 1);
      const u = side * EYE.x + x;
      const low = EYE.y + EYE.tall * Math.sqrt(1 - sq(x / EYE.wide));
      upper.push(at(u, Math.min(low, lid(u, open)) - 0.006));
      lower.push(at(u, low));
    }
    c.save();
    c.beginPath();
    path([...upper, ...lower.toReversed()]);
    c.clip();
    const x = (side * EYE.x + gaze[0]) * r;
    const y = (EYE.y + 0.004 + gaze[1] + bow(EYE.x, EYE.y)) * r;
    circle(x, y, 0.083 * r);
    c.fillStyle = dark;
    c.fill();
    for (let i = 0; i < 30; i++) {
      const [dx, dy] = [Math.cos((i / 15) * Math.PI) * r, Math.sin((i / 15) * Math.PI) * r];
      stroke([[x + dx * 0.046, y + dy * 0.046], [x + dx * 0.071, y + dy * 0.071]], bright, Math.max(0.8, r / 380));
    }
    circle(x - 0.026 * r, y + 0.022 * r, 0.013 * r);
    c.fillStyle = bright;
    c.fill();
    c.restore();
    if (r < 100) {
      stroke(upper, dark, r * 0.028);
      stroke(lower, dark, r * 0.008);
      return;
    }
    const outwards = (all) => (side > 0 ? all : all.toReversed());
    const crease = [];
    for (let i = 0; i <= 24; i++) {
      const x = 0.178 * (i / 12 - 1);
      const u = side * EYE.x + x;
      crease.push(at(u, EYE.y - (EYE.tall + 0.02) * Math.sqrt(1 - sq(x / 0.186)) - 0.004));
    }
    taper(outwards(crease), dark, r * 0.013, (t) => Math.sin(Math.PI * Math.min(1, t * 0.94 + 0.03)) ** 0.8);
    const last = outwards(upper).at(-1);
    const lash = [...outwards(upper), [last[0] + side * r * 0.016, last[1] + r * 0.004]];
    taper(lash, dark, r * 0.034, (t) => 0.3 + 0.7 * Math.sin(Math.PI * Math.min(1, t * 0.86 + 0.04)) - 0.55 * Math.max(0, t - 0.8) / 0.2 * 0.55);
    taper(outwards(lower), dark, r * 0.012, (t) => 0.35 + 0.65 * Math.sin(Math.PI * t));
  }

  function lips() {
    const top = [];
    const bottom = [];
    for (let i = -20; i <= 20; i++) {
      const u = (i / 20) * 0.285;
      const half = (0.0035 + 0.0085 * (1 - sq(i / 20))) * (r < 60 ? 2.2 : 1);
      top.push(at(u, mouth(u) - half));
      bottom.unshift(at(u, mouth(u) + half));
    }
    fill([...top, ...bottom], dark);
  }

  function star(x, y, size) {
    const points = [];
    for (let i = 0; i < 8; i++) {
      const [angle, far] = [(i / 4) * Math.PI, i % 2 ? size * 0.226 : size];
      points.push([x + Math.cos(angle) * far, y + Math.sin(angle) * far]);
    }
    fill(points, ink);
  }

  function ray(turn, wavy) {
    const [from, to] = [r * 1.035, r * (wavy ? rays.wavy : rays.straight)];
    const on = (across, along) => {
      const sway = wavy ? Math.sin(along * Math.PI * 2.1) * 0.05 * (0.35 + along) : 0;
      const angle = (turn - 0.25) * 2 * Math.PI + across * (Math.PI / rays.count) * 0.93 * (1 - along) + sway;
      const far = from + (to - from) * along;
      return [Math.cos(angle) * far, Math.sin(angle) * far];
    };
    const heading = (turn - 0.25) * 2 * Math.PI;
    const shaded = Math.cos(heading) * -0.66 - Math.sin(heading) * -0.75 < 0 ? 1 : -1;
    const side = (across, end) => Array.from({ length: 21 }, (_, i) => on(across, (i / 20) * end));
    const edge = [...side(-1, 1), ...side(1, 1).reverse(), on(-1, 0)];
    if (bold) return fill(edge, ink);
    fill(edge, ground);
    const isSmall = r < 80;
    const [hatches, apart, outline, hatch] = isSmall ? [3, 2, 1, 0.6] : [6, 1, 1.3, 1];
    stroke(edge, ink, Math.max(outline, r / 230));
    for (let i = 0; i < hatches; i++) stroke(side(shaded * (0.86 - i * apart * 0.17), 0.9 - i * apart * 0.13), ink, Math.max(hatch, r / 330) * (1.25 - i * 0.09));
    if (!isSmall) taper(side(shaded, 1), ink, r / 62, (t) => Math.sqrt(1 - t));
  }

  return { measure, look, face, star };
}

export function draw(canvas, { kind, ground, ink, place, stars, fine }) {
  const c = canvas.getContext("2d");
  const engraved = engraver(c, { kind, ground, ink, fine });
  let w, h, r, middle;
  let gaze = AHEAD;
  let open = 0;

  function measure() {
    const dense = Math.min(2, devicePixelRatio || 1);
    [w, h] = [canvas.offsetWidth, canvas.offsetHeight];
    [canvas.width, canvas.height] = [w * dense, h * dense];
    c.setTransform(dense, 0, 0, dense, 0, 0);
    const [x, y, radius] = place(w, h);
    [middle, r] = [[x, y], radius];
    engraved.measure(r);
  }

  function paint() {
    c.clearRect(0, 0, w, h);
    c.lineCap = c.lineJoin = "round";
    if (stars) for (const [x, y, size] of stars(w)) engraved.star(x * w, y * h, size);
    engraved.face(...middle);
  }

  let frame = 0;
  let bored;
  let painted = 0;
  let want = { gaze, open };
  function move(now) {
    frame = 0;
    if (now - painted < 32) {
      frame = requestAnimationFrame(move);
      return;
    }
    painted = now;
    const [x, y, lids] = [want.gaze[0] - gaze[0], want.gaze[1] - gaze[1], want.open - open];
    if (Math.abs(x) + Math.abs(y) + Math.abs(lids) < 0.0015) return;
    gaze = [gaze[0] + x * 0.088, gaze[1] + y * 0.088];
    open += lids * 0.0975;
    engraved.look(gaze, open);
    paint();
    frame = requestAnimationFrame(move);
  }
  const turn = (to) => {
    want = to;
    frame ||= requestAnimationFrame(move);
  };

  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const resized = new ResizeObserver(() => {
    measure();
    paint();
  });
  resized.observe(canvas);

  return {
    follow({ clientX, clientY }) {
      if (still.matches || !middle) return;
      const box = canvas.getBoundingClientRect();
      const [x, y] = [clientX - box.left - middle[0], clientY - box.top - middle[1]];
      const far = Math.hypot(x, y) || 1;
      const much = Math.min(1, far / r) / far;
      turn({ gaze: [x * much * 0.075, 0.012 + y * much * 0.03], open: 0.32 });
      clearTimeout(bored);
      bored = setTimeout(() => turn({ gaze: [0, 0.014], open: -0.12 }), 1600);
    },
    stop() {
      resized.disconnect();
      clearTimeout(bored);
      cancelAnimationFrame(frame);
    },
  };
}
