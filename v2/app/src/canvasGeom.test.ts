import {
  defaultCornerLeds,
  dist,
  edgeLedCounts,
  scaleCornerLeds,
  ledNumberAt,
  pointOnPolyline,
  polylineLength,
  shapePoints,
  type MonitorBox,
} from "./canvasGeom.ts";

function assert(cond: unknown, msg: string) {
  if (!cond) throw new Error(msg);
}

const monitors: MonitorBox[] = [
  { id: "left", x: 24, y: 40, w: 280, h: 160 },
  { id: "right", x: 330, y: 58, w: 210, h: 150 },
];

const ring = shapePoints("ring", monitors, "tl", true);
const start = pointOnPolyline(ring, 0);
const quarter = pointOnPolyline(ring, 0.25);
const end = pointOnPolyline(ring, 1);
assert(dist(start, quarter) > 8, "closed loop 25% must leave the start corner");
assert(dist(start, end) < 0.01, "closed loop 100% returns to start geometrically");
assert(ledNumberAt(0, 120) === 1, "0% is LED #1");
assert(ledNumberAt(1, 120) === 120, "100% is LED #N, not broken");
assert(ledNumberAt(0, 120) !== ledNumberAt(1, 120), "0% LED index differs from 100%");

const peri = polylineLength(ring);
assert(peri > 0, "perimeter length must be > 0");
const mid = pointOnPolyline(ring, 0.5);
assert(Number.isFinite(mid.x) && Number.isFinite(mid.y), "midpoint exists");

const bridge = shapePoints("bridge", monitors, "br", true);
assert(bridge.length >= 8, "bridge must walk around both monitors");
const b0 = pointOnPolyline(bridge, 0);
const b1 = pointOnPolyline(bridge, 1);
assert(dist(b0, b1) > 4, "bridge 0% and 100% are distinct");
const left = monitors[0];
const right = monitors[1];
const hitsLeft = bridge.some((p) => p.x >= left.x && p.x <= left.x + left.w);
const hitsRight = bridge.some((p) => p.x >= right.x && p.x <= right.x + right.w);
assert(hitsLeft && hitsRight, "bridge path must visit both monitors");

const wide: MonitorBox = { id: "uw", x: 0, y: 0, w: 320, h: 120, logicalW: 2560, logicalH: 1080 };
const corners219 = defaultCornerLeds(106, "ring", wide, "tl", true);
const top = corners219[1] - corners219[0];
const side = corners219[2] - corners219[1];
assert(top > side, "21:9 top edge must be longer than the side");
assert(top !== 26, "21:9 must not use 25/25/25/25");
const edges = edgeLedCounts(corners219, 106, true);
assert(edges.reduce((a, b) => a + b, 0) === 106, "edge checksum 106/106");

const uMon: MonitorBox = { id: "u", x: 0, y: 0, w: 320, h: 180, logicalW: 1920, logicalH: 1080 };
const uCorners = defaultCornerLeds(108, "u", uMon, "bl", true);
const uEdges = edgeLedCounts(uCorners, 108, false);
assert(uCorners.length === 4, "U shape has 4 vertices");
assert(uEdges.reduce((a, b) => a + b, 0) === 108, "open U edges must sum to 108/108");
assert(uCorners[0] === 0 && uCorners[uCorners.length - 1] === 107, "open strip uses LED 0 and LED N-1");
const scaled = scaleCornerLeds([0, 34, 53, 87], 108, 106, true);
assert(scaled[0] === 0 && scaled[1] === 33 && scaled[2] === 52 && scaled[3] === 85, "108→106 keeps corner proportions");

console.log("canvasGeom tests ok");
