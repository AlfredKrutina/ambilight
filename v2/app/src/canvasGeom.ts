export type Pt = { x: number; y: number };
export type Corner = "tl" | "tr" | "br" | "bl";
export type Shape = "ring" | "u" | "edge" | "l" | "bridge" | "desk";
export type MonitorBox = {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  aspectLabel?: string;
  resolution?: string;
  logicalW?: number;
  logicalH?: number;
  logicalX?: number;
  logicalY?: number;
  screenX?: number;
  screenY?: number;
};

export type StripLayout = {
  shape: string;
  clockwise: boolean;
  start_corner: string;
  start_led: number;
  corner_1_led: number;
  corner_2_led: number;
  corner_3_led: number;
  end_led: number;
  gap_leds: number;
  monitor_ids: string[];
  corners: { led_index: number; monitor_stable_id: string; corner: string; u: number; v: number }[];
};

export function dist(a: Pt, b: Pt): number {
  return Math.hypot(b.x - a.x, b.y - a.y);
}

export function polylineLength(pts: Pt[]): number {
  let n = 0;
  for (let i = 0; i < pts.length - 1; i++) n += dist(pts[i], pts[i + 1]);
  return n;
}

/** Walk the polyline by real segment length. t=0 is start, t=1 is the last vertex. */
export function pointOnPolyline(pts: Pt[], t: number): Pt {
  if (pts.length === 0) return { x: 0, y: 0 };
  if (pts.length === 1) return pts[0];
  const clamped = Math.max(0, Math.min(1, t));
  if (clamped <= 0) return { ...pts[0] };
  if (clamped >= 1) return { ...pts[pts.length - 1] };
  const total = polylineLength(pts);
  if (total <= 0) return { ...pts[0] };
  let remain = clamped * total;
  for (let i = 0; i < pts.length - 1; i++) {
    const len = dist(pts[i], pts[i + 1]);
    if (remain <= len || i === pts.length - 2) {
      const u = len <= 0 ? 0 : Math.min(1, remain / len);
      return {
        x: pts[i].x + (pts[i + 1].x - pts[i].x) * u,
        y: pts[i].y + (pts[i + 1].y - pts[i].y) * u,
      };
    }
    remain -= len;
  }
  return { ...pts[pts.length - 1] };
}

export function ledNumberAt(t: number, ledCount: number): number {
  if (ledCount < 1) return 0;
  const clamped = Math.max(0, Math.min(1, t));
  return Math.min(ledCount, Math.max(1, Math.round(clamped * (ledCount - 1)) + 1));
}

export function inset(m: MonitorBox, d: number): MonitorBox {
  return { id: m.id, x: m.x + d, y: m.y + d, w: Math.max(8, m.w - d * 2), h: Math.max(8, m.h - d * 2) };
}

export function cornersOf(m: MonitorBox): Record<Corner, Pt> {
  return {
    tl: { x: m.x, y: m.y },
    tr: { x: m.x + m.w, y: m.y },
    br: { x: m.x + m.w, y: m.y + m.h },
    bl: { x: m.x, y: m.y + m.h },
  };
}

const CW: Corner[] = ["tl", "tr", "br", "bl"];

export function rotateCorners(start: Corner, clockwise: boolean): Corner[] {
  const order = clockwise ? CW : [...CW].reverse();
  const i = Math.max(0, order.indexOf(start));
  return [...order.slice(i), ...order.slice(0, i)];
}

export function orderedCorners(start: Corner, clockwise: boolean, shape: Shape): Corner[] {
  const seq = rotateCorners(start, clockwise);
  if (shape === "u") return seq;
  if (shape === "l") return seq.slice(0, 3);
  if (shape === "edge" || shape === "desk") {
    if (start === "tl" || start === "tr") return clockwise ? ["tl", "tr"] : ["tr", "tl"];
    return clockwise ? ["bl", "br"] : ["br", "bl"];
  }
  return seq;
}

export function isClosedShape(shape: Shape | string): boolean {
  return shape === "ring" || shape === "bridge";
}

function edgeLen(a: Corner, b: Corner, w: number, h: number): number {
  const horiz = (a === "tl" || a === "tr") && (b === "tl" || b === "tr")
    || (a === "bl" || a === "br") && (b === "bl" || b === "br");
  return horiz ? w : h;
}

export function edgeLabels(names: Corner[], closed: boolean): string[] {
  const labels: string[] = [];
  const last = closed ? names.length : Math.max(0, names.length - 1);
  for (let i = 0; i < last; i++) {
    const a = names[i];
    const b = names[(i + 1) % names.length];
    if (!a || !b) break;
    if ((a === "tl" && b === "tr") || (a === "tr" && b === "tl")) labels.push("Top");
    else if ((a === "tr" && b === "br") || (a === "br" && b === "tr")) labels.push("Right");
    else if ((a === "br" && b === "bl") || (a === "bl" && b === "br")) labels.push("Bottom");
    else if ((a === "bl" && b === "tl") || (a === "tl" && b === "bl")) labels.push("Left");
    else labels.push(`${a}-${b}`);
  }
  return labels;
}

function ringPoints(m: MonitorBox, start: Corner, clockwise: boolean): Pt[] {
  const c = cornersOf(m);
  const seq = rotateCorners(start, clockwise).map((k) => c[k]);
  return [...seq, seq[0]];
}

function uPoints(m: MonitorBox, start: Corner, clockwise: boolean): Pt[] {
  const ring = ringPoints(m, start, clockwise);
  return ring.slice(0, 4);
}

function lPoints(m: MonitorBox, start: Corner, clockwise: boolean): Pt[] {
  const ring = ringPoints(m, start, clockwise);
  return ring.slice(0, 3);
}

function edgePoints(m: MonitorBox, start: Corner, clockwise: boolean): Pt[] {
  const c = cornersOf(m);
  if (start === "tl" || start === "tr") {
    return clockwise ? [c.tl, c.tr] : [c.tr, c.tl];
  }
  return clockwise ? [c.bl, c.br] : [c.br, c.bl];
}

function bridgePoints(aRaw: MonitorBox, bRaw: MonitorBox, start: Corner, clockwise: boolean): Pt[] {
  const a = aRaw;
  const b = bRaw;
  const aroundA = ringPoints(a, start, clockwise);
  const cB = cornersOf(b);
  const enter: Corner = clockwise ? "tl" : "tr";
  const aroundB = ringPoints(b, enter, clockwise);
  const exitA = aroundA[aroundA.length - 2] ?? aroundA[0];
  const enterB = cB[enter];
  return [...aroundA.slice(0, -1), exitA, enterB, ...aroundB];
}

export function shapePoints(
  shape: Shape,
  monitors: MonitorBox[],
  start: Corner,
  clockwise: boolean,
): Pt[] {
  const a = inset(monitors[0] ?? { id: "m", x: 40, y: 48, w: 280, h: 168 }, 14);
  const b = inset(monitors[1] ?? { id: "n", x: a.x + a.w + 36, y: a.y + 12, w: 220, h: 150 }, 14);
  switch (shape) {
    case "ring":
      return ringPoints(a, start, clockwise);
    case "u":
      return uPoints(a, start, clockwise);
    case "l":
      return lPoints(a, start, clockwise);
    case "edge":
      return edgePoints(a, start, clockwise);
    case "bridge":
      return bridgePoints(a, b, start, clockwise);
    case "desk":
      return [
        { x: a.x, y: a.y + a.h + 18 },
        { x: a.x + a.w, y: a.y + a.h + 18 },
      ];
  }
}

export function aspectLabel(w: number, h: number): string {
  const r = w / Math.max(1, h);
  const candidates: [number, string][] = [
    [21 / 9, "21:9"],
    [32 / 9, "32:9"],
    [16 / 9, "16:9"],
    [16 / 10, "16:10"],
    [4 / 3, "4:3"],
    [9 / 16, "9:16"],
  ];
  let best = candidates[0];
  for (const c of candidates) {
    if (Math.abs(c[0] - r) < Math.abs(best[0] - r)) best = c;
  }
  return best[1];
}

function edgeLens(shape: Shape, w: number, h: number, start: Corner, clockwise: boolean): number[] {
  const names = orderedCorners(start, clockwise, shape);
  const closed = isClosedShape(shape);
  const lens: number[] = [];
  const last = closed ? names.length : names.length - 1;
  for (let i = 0; i < last; i++) {
    const a = names[i];
    const b = names[(i + 1) % names.length];
    lens.push(edgeLen(a, b, w, h));
  }
  return lens.length ? lens : [w];
}

function distribute(count: number, lens: number[]): number[] {
  const total = lens.reduce((a, b) => a + b, 0) || 1;
  const raw = lens.map((l) => Math.max(1, Math.round((count * l) / total)));
  let sum = raw.reduce((a, b) => a + b, 0);
  while (sum > count) {
    const i = raw.indexOf(Math.max(...raw));
    if (raw[i] > 1) {
      raw[i] -= 1;
      sum -= 1;
    } else break;
  }
  while (sum < count) {
    const i = lens.indexOf(Math.max(...lens));
    raw[i] += 1;
    sum += 1;
  }
  return raw;
}

export function defaultCornerLeds(
  ledCount: number,
  shape: Shape,
  mon: MonitorBox,
  start: Corner,
  clockwise: boolean,
): number[] {
  const w = mon.logicalW || mon.w;
  const h = mon.logicalH || mon.h;
  const n = Math.max(1, ledCount);
  const counts = distribute(n, edgeLens(shape, w, h, start, clockwise));
  const closed = isClosedShape(shape);
  const leds = [0];
  let idx = 0;
  counts.forEach((c, i) => {
    idx += c;
    const lastOpen = !closed && i === counts.length - 1;
    if (closed && i === counts.length - 1) return;
    leds.push(lastOpen ? n - 1 : Math.min(n - 1, idx));
  });
  return leds;
}

/** Scale corner indices from one strip length to another, then keep them valid. */
export function scaleCornerLeds(corners: number[], fromCount: number, toCount: number, closed: boolean): number[] {
  const from = Math.max(1, fromCount);
  const to = Math.max(1, toCount);
  if (!corners.length) return [];
  if (from === to) return sanitizeCornerLeds(corners, to, closed);
  return sanitizeCornerLeds(
    corners.map((v) => Math.round((Math.max(0, v) * to) / from)),
    to,
    closed,
  );
}

/** Keep corner LEDs in 0..ledCount-1 with strictly rising indices. Start may be offset. */
export function sanitizeCornerLeds(corners: number[], ledCount: number, closed: boolean): number[] {
  const n = Math.max(1, ledCount);
  if (!corners.length) return [];
  const next = corners.map((v) => Math.max(0, Math.min(n - 1, Math.round(Number(v) || 0))));
  if (!closed) next[next.length - 1] = n - 1;
  const startHi = next.length > 1 ? Math.max(0, (next[1] ?? n) - 1) : n - 1;
  next[0] = Math.max(0, Math.min(startHi, next[0] ?? 0));
  for (let i = 1; i < next.length; i++) {
    const lo = (next[i - 1] ?? 0) + 1;
    const hi = i === next.length - 1 ? n - 1 : Math.max(lo, (next[i + 1] ?? n) - 1);
    next[i] = Math.max(lo, Math.min(Math.min(n - 1, hi), next[i] ?? 0));
  }
  if (next.length > 1) {
    next[0] = Math.max(0, Math.min((next[1] ?? n) - 1, next[0] ?? 0));
  }
  return next;
}

export function clampCornerLed(
  corners: number[],
  index: number,
  value: number,
  ledCount: number,
  closed: boolean,
): number {
  const n = Math.max(1, ledCount);
  const len = corners.length;
  if (len < 1) return 0;
  const i = Math.max(0, Math.min(len - 1, index));
  if (!closed && i === len - 1) return n - 1;
  const raw = Math.max(0, Math.min(n - 1, Math.round(Number(value) || 0)));
  const lo = i === 0 ? 0 : (corners[i - 1] ?? 0) + 1;
  const hi = i === 0
    ? Math.max(0, (corners[1] ?? n) - 1)
    : i === len - 1
      ? n - 1
      : Math.max(lo, (corners[i + 1] ?? n) - 1);
  return Math.max(lo, Math.min(hi, raw));
}

/** LED counts per edge. Always sums to ledCount. */
export function edgeLedCounts(corners: number[], ledCount: number, closed: boolean): number[] {
  if (corners.length < 2 || ledCount < 1) return [];
  const pts =
    closed && corners.length > 2 && corners[0] === corners[corners.length - 1]
      ? corners.slice(0, -1)
      : corners;
  const out: number[] = [];
  if (closed) {
    for (let i = 0; i < pts.length; i++) {
      const a = pts[i];
      const b = pts[(i + 1) % pts.length];
      out.push(Math.max(0, b > a ? b - a : ledCount - a + b));
    }
    return out;
  }
  for (let i = 0; i < pts.length - 1; i++) {
    const a = pts[i];
    const last = i === pts.length - 2;
    out.push(Math.max(0, last ? ledCount - a : pts[i + 1] - a));
  }
  return out;
}

export function pointOnMappedPath(
  pts: Pt[],
  corners: number[],
  led: number,
  ledCount: number,
  closed: boolean,
): Pt {
  if (pts.length === 0) return { x: 0, y: 0 };
  if (pts.length === 1 || ledCount <= 1) return { ...pts[0] };
  const counts = edgeLedCounts(corners, ledCount, closed);
  if (!counts.length) return pointOnPolyline(pts, led / Math.max(1, ledCount - 1));
  const origin = corners[0] ?? 0;
  const clampedLed = Math.max(0, Math.min(ledCount - 1, led));
  let remain = closed
    ? ((clampedLed - origin) % ledCount + ledCount) % ledCount
    : Math.max(0, clampedLed - origin);
  const edgeN = Math.min(counts.length, pts.length - 1);
  for (let i = 0; i < edgeN; i++) {
    const span = Math.max(1, counts[i]);
    const last = i === edgeN - 1;
    if (remain < span || last) {
      const t = Math.min(1, remain / span);
      const a = pts[i];
      const b = pts[Math.min(i + 1, pts.length - 1)];
      return { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t };
    }
    remain -= span;
  }
  return { ...pts[pts.length - 1] };
}

export function layoutMonitorsReal(monitors: MonitorBox[], width: number, height: number): MonitorBox[] {
  if (!monitors.length) return [];
  const hasPos = monitors.some((m) => m.logicalX != null || m.screenX != null || m.logicalY != null || m.screenY != null);
  if (!hasPos) {
    const padX = 28;
    const padTop = 36;
    const padBot = 28;
    const gap = 22;
    const n = Math.max(1, monitors.length);
    const availW = Math.max(120, width - padX * 2 - gap * (n - 1));
    const availH = Math.max(80, height - padTop - padBot);
    const aspects = monitors.map((m) => Math.max(0.3, (m.logicalW || m.w || 16) / Math.max(1, m.logicalH || m.h || 9)));
    const sumAspect = aspects.reduce((a, b) => a + b, 0) || 1.6;
    let h = Math.min(availH, availW / sumAspect);
    const widths = aspects.map((a) => h * a);
    const totalNeed = widths.reduce((a, b) => a + b, 0);
    if (totalNeed > availW) h *= availW / totalNeed;
    const laidW = aspects.map((a) => h * a);
    const totalW = laidW.reduce((a, b) => a + b, 0) + gap * (n - 1);
    let x = (width - totalW) / 2;
    const y0 = padTop + (availH - h) / 2;
    return monitors.map((m, i) => {
      const box = {
        ...m,
        x,
        y: y0,
        w: laidW[i],
        h,
        aspectLabel: m.aspectLabel || aspectLabel(m.logicalW || m.w, m.logicalH || m.h),
      };
      x += laidW[i] + gap;
      return box;
    });
  }
  const minX = Math.min(...monitors.map((m) => m.logicalX ?? m.screenX ?? 0));
  const minY = Math.min(...monitors.map((m) => m.logicalY ?? m.screenY ?? 0));
  const maxX = Math.max(...monitors.map((m) => (m.logicalX ?? m.screenX ?? 0) + (m.logicalW || m.w || 1920)));
  const maxY = Math.max(...monitors.map((m) => (m.logicalY ?? m.screenY ?? 0) + (m.logicalH || m.h || 1080)));
  const spanX = Math.max(1, maxX - minX);
  const spanY = Math.max(1, maxY - minY);
  const scale = Math.min((width - 24) / spanX, (height - 24) / spanY);
  return monitors.map((m) => ({
    ...m,
    x: 12 + ((m.logicalX ?? m.screenX ?? 0) - minX) * scale,
    y: 12 + ((m.logicalY ?? m.screenY ?? 0) - minY) * scale,
    w: (m.logicalW || m.w || 1920) * scale,
    h: (m.logicalH || m.h || 1080) * scale,
    aspectLabel: m.aspectLabel || aspectLabel(m.logicalW || m.w, m.logicalH || m.h),
  }));
}

export function nearCorner(m: MonitorBox, p: Pt, maxDist = 22): Corner | null {
  const c = cornersOf(inset(m, 14));
  let best: Corner | null = null;
  let bestD = maxDist;
  (Object.keys(c) as Corner[]).forEach((k) => {
    const d = dist(c[k], p);
    if (d < bestD) {
      bestD = d;
      best = k;
    }
  });
  return best;
}
