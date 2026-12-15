// The sun and the moon, drawn like an old engraving. A face is a relief: `height` says how far
// each point sticks out, `tone` lights it from the upper left, and every line across it is as
// thick as the tone there. Points are in radii from the middle of the face, so 1 is its edge.

const EYE = { x: 0.33, y: -0.12, wide: 0.165, tall: 0.115 };
const CRATERS = [
  // Across, down, size.
  [-0.42, -0.62, 0.085], [-0.2, -0.76, 0.045], [0.5, -0.55, 0.06], [-0.7, 0.18, 0.065],
  [0.58, 0.42, 0.08], [-0.46, 0.62, 0.055], [0.28, 0.8, 0.05], [0.1, -0.6, 0.03],
];
const LINES = 84; // From the middle to the edge, twice over.
const RELIEF = 0.16; // How far a bump moves the lines that cross it.
const AHEAD = [0, 0.01];

const sq = (n) => n * n;
/** e to the -n, or nothing where it's too small to see, which is most of the face. */
const fade = (n) => (n > 9 ? 0 : Math.exp(-n));
/** A soft bump around (x, y). */
const bump = (u, v, x, y, wide, tall) => fade(sq((u - x) / wide) + sq((v - y) / tall));
/** From 0 to 1 between two places. */
const ramp = (from, to, at) => {
  const t = Math.min(1, Math.max(0, (at - from) / (to - from)));
  return t * t * (3 - 2 * t);
};
const ball = (u, v) => 0.9 * Math.sqrt(Math.max(0.0004, 1 - u * u - v * v));
const mouth = (u) => 0.45 + 0.22 * u * u + 0.05 * u;
/** The edge of an upper eyelid. The two aren't quite level. */
const lid = (u, open) => EYE.y + 0.012 - open * 0.075 + 0.12 * sq(Math.abs(u) - EYE.x) + (u < 0 ? -0.006 : 0.008);
/** Above 0 inside an eye, or inside something `more` bigger around it. */
const inEye = (u, v, more = 0) => 1 - sq((Math.abs(u) - EYE.x) / (EYE.wide + more)) - sq((v - EYE.y) / (EYE.tall + more));

function height(u, v, open, moon) {
  const a = Math.abs(u); // Both halves of the face at once.
  let h = ball(u, v);

  // Eyebrows, one a little higher, and the hollows under them.
  const right = ramp(-0.12, 0.12, u);
  const brow = -0.303 - 0.057 * right + (a - 0.3) * (0.14 - 0.09 * right);
  h += 0.075 * bump(a, v, 0.32, brow, 0.2, 0.05) - 0.1 * bump(a, v, 0.3, -0.16, 0.17, 0.1);

  // Nose, its tip and its sides, and the groove below.
  h += 0.17 * fade(sq(u / 0.062)) * ramp(-0.34, 0.1, v) * (1 - ramp(0.17, 0.25, v));
  h += 0.1 * bump(u, v, 0, 0.16, 0.078, 0.066) + 0.05 * bump(a, v, 0.082, 0.185, 0.038, 0.038);
  h -= 0.014 * bump(u, v, 0, 0.31, 0.028, 0.06);

  // Cheeks, and the fold from the nose to the corner of the mouth.
  h += 0.08 * bump(a, v, 0.44, 0.17, 0.19, 0.16);
  const along = Math.min(1, Math.max(0, ((a - 0.13) * 0.14 + (v - 0.2) * 0.25) / (sq(0.14) + sq(0.25))));
  const off = sq(a - 0.13 - 0.14 * along - 0.03 * Math.sin(along * 3.1)) + sq(v - 0.2 - 0.25 * along);
  h -= 0.017 * fade(off / sq(0.024));

  // Lips, the line between them, and the chin.
  const line = mouth(u);
  h += 0.03 * bump(u, v, 0, line - 0.04, 0.2, 0.03) + 0.045 * bump(u, v, 0, line + 0.045, 0.17, 0.036);
  h -= 0.03 * fade(sq((v - line) / 0.014)) * (1 - ramp(0.22, 0.31, a));
  h += 0.06 * bump(u, v, 0, 0.72, 0.15, 0.09) - 0.03 * bump(u, v, 0, 0.59, 0.15, 0.035);

  // Eyes, the lids over them, and the bags under them.
  const eye = inEye(u, v);
  if (eye > 0) h += 0.07 * Math.sqrt(eye);
  const cover = inEye(u, v, 0.02);
  if (cover > 0 && v < lid(u, open)) h += 0.05 + 0.07 * Math.sqrt(cover);
  h += 0.04 * bump(a, v, 0.33, 0.045, 0.13, 0.03) - 0.03 * bump(a, v, 0.34, 0.095, 0.13, 0.016);

  if (moon) {
    for (const [x, y, size] of CRATERS) {
      if (Math.abs(u - x) > 2 * size || Math.abs(v - y) > 2 * size) continue;
      const d = Math.sqrt(sq(u - x) + sq(v - y)) / size;
      h += 0.34 * size * (fade(sq((d - 1) / 0.24)) - fade(sq(sq(d / 0.75))));
    }
  }
  return h;
}

/** How bright a point is, from 0 to 1, and how far it sticks out of the ball. */
function tone(u, v, open, moon) {
  // How steep it is, measured towards the middle, because there's nothing past the edge.
  const [eu, ev] = [u > 0 ? -0.004 : 0.004, v > 0 ? -0.004 : 0.004];
  const light = moon ? [-0.56, -0.33, 0.76] : [-0.34, -0.3, 0.89];
  const h = height(u, v, open, moon);
  const du = (height(u + eu, v, open, moon) - h) / eu;
  const dv = (height(u, v + ev, open, moon) - h) / ev;
  let bright = Math.max(0, (light[2] - du * light[0] - dv * light[1]) / Math.sqrt(du * du + dv * dv + 1));
  const under = v - lid(u, open);
  if (under >= 0 && inEye(u, v) > 0) bright = Math.min(1, bright * 0.6 + 0.5) * (0.35 + 0.65 * ramp(0, 0.03, under));
  return { bright, relief: h - ball(u, v) };
}

/**
 * Draws a face on a canvas, and again whenever the canvas changes size.
 * `place` says where: the middle and the radius, in pixels, for a width and height.
 */
export function draw(canvas, { kind, ground, ink, place, stars }) {
  const moon = kind === "moon";
  // The moon is light lines on the dark, and the sun is dark lines on the light.
  const [dark, light] = moon ? [ground, ink] : [ink, ground];
  const c = canvas.getContext("2d");
  let w, h, r, middle, lines;
  let gaze = AHEAD;
  let open = 0;

  function measure() {
    const dense = Math.min(2, devicePixelRatio || 1);
    [w, h] = [canvas.offsetWidth, canvas.offsetHeight];
    [canvas.width, canvas.height] = [w * dense, h * dense];
    c.setTransform(dense, 0, 0, dense, 0, 0);
    const [x, y, radius] = place(w, h);
    [middle, r] = [[x, y], radius];
    const gap = Math.max(3.6, r / LINES);
    lines = [];
    for (let y = gap / 2 - r; y < r; y += gap) {
      const v = y / r;
      const half = r * Math.sqrt(1 - v * v);
      const points = [];
      for (let x = -half; x <= half; x += 2.5) points.push({ u: x / r, v, ...tone(x / r, v, open, moon) });
      lines.push({ y, gap, points });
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
  const circle = (x, y, radius) => {
    c.beginPath();
    c.arc(x, y, radius, 0, 2 * Math.PI);
  };
  /** Where a point of the face ends up, moved by the relief like the lines are. */
  const at = (u, v) => [u * r, (v - RELIEF * (height(u, v, open, moon) - ball(u, v))) * r];

  function paint() {
    c.clearRect(0, 0, w, h);
    c.lineCap = c.lineJoin = "round";
    if (stars) for (const [x, y, size] of stars(w)) star(x * w, y * h, size);
    c.save();
    c.translate(...middle);
    if (!moon) for (let i = 0; i < 28; i++) ray(i / 28, i % 2 === 1);
    circle(0, 0, r);
    c.fillStyle = ground;
    c.fill();
    for (const line of lines) engrave(line);
    eye(-1);
    eye(1);
    lips();
    circle(0, 0, r);
    c.strokeStyle = ink;
    c.lineWidth = Math.max(1.4, r / 210);
    c.stroke();
    c.restore();
  }

  function engrave({ y, gap, points }) {
    let top = [];
    let bottom = [];
    const end = () => {
      if (top.length > 1) fill([...top, ...bottom.reverse()], ink);
      [top, bottom] = [[], []];
    };
    for (const { u, bright, relief } of points) {
      const weight = moon ? Math.max(0, bright * 1.16 - 0.1) ** 1.25 : Math.max(0, (1 - bright) * 1.5 - 0.06) ** 0.85;
      const half = (Math.min(0.94, weight) * gap) / 2;
      if (half < 0.22) {
        end();
        continue;
      }
      const moved = y - relief * r * RELIEF;
      top.push([u * r, moved - half]);
      bottom.push([u * r, moved + half]);
    }
    end();
  }

  function eye(side) {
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
    const y = (EYE.y + 0.004 + gaze[1]) * r;
    circle(x, y, 0.083 * r);
    c.fillStyle = dark;
    c.fill();
    for (let i = 0; i < 30; i++) {
      const [dx, dy] = [Math.cos((i / 15) * Math.PI) * r, Math.sin((i / 15) * Math.PI) * r];
      stroke([[x + dx * 0.046, y + dy * 0.046], [x + dx * 0.071, y + dy * 0.071]], light, Math.max(0.8, r / 380));
    }
    circle(x - 0.026 * r, y + 0.022 * r, 0.013 * r);
    c.fillStyle = light;
    c.fill();
    c.restore();
    stroke(upper, dark, r * 0.028);
    stroke(lower, dark, r * 0.008);
  }

  function lips() {
    const top = [];
    const bottom = [];
    for (let i = -20; i <= 20; i++) {
      const u = (i / 20) * 0.285;
      const half = 0.0035 + 0.0085 * (1 - sq(i / 20));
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

  /** `turn` is how far around the sun it is, from 0 to 1. */
  function ray(turn, wavy) {
    const [from, to] = [r * 1.035, r * (wavy ? 1.4 : 1.5)];
    // A place on the ray: from -1 to 1 across it, and from 0 to 1 along it.
    const on = (across, along) => {
      const sway = wavy ? Math.sin(along * Math.PI * 2.1) * 0.05 * (0.35 + along) : 0;
      const angle = (turn - 0.25) * 2 * Math.PI + across * (Math.PI / 28) * 0.93 * (1 - along) + sway;
      const far = from + (to - from) * along;
      return [Math.cos(angle) * far, Math.sin(angle) * far];
    };
    const side = (across, end) => Array.from({ length: 21 }, (_, i) => on(across, (i / 20) * end));
    const edge = [...side(-1, 1), ...side(1, 1).reverse(), on(-1, 0)];
    fill(edge, ground);
    stroke(edge, ink, Math.max(1.3, r / 230));
    for (let i = 0; i < 6; i++) stroke(side(0.86 - i * 0.17, 0.9 - i * 0.13), ink, Math.max(1, r / 330));
  }

  let frame = 0;
  let bored;
  let want = { gaze, open };
  function move() {
    frame = 0;
    const [x, y, lids] = [want.gaze[0] - gaze[0], want.gaze[1] - gaze[1], want.open - open];
    if (Math.abs(x) + Math.abs(y) + Math.abs(lids) < 0.0015) return;
    gaze = [gaze[0] + x * 0.045, gaze[1] + y * 0.045];
    open += lids * 0.05;
    // Only what's around the eyes changes.
    for (const { points } of lines) {
      if (Math.abs(points[0].v - EYE.y) > 0.15) continue;
      for (const point of points) {
        if (Math.abs(Math.abs(point.u) - EYE.x) < 0.2) Object.assign(point, tone(point.u, point.v, open, moon));
      }
    }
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
    /** Looks at the pointer, slowly, then loses interest. */
    follow({ clientX, clientY }) {
      if (still.matches || !lines) return;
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
