import {
  applyLightScrub,
  magneticSnap,
  stepDial,
  UndoStack,
  wheelBrightness,
} from "./controls/headless.ts";

function assert(cond: unknown, msg: string) {
  if (!cond) throw new Error(msg);
}

assert(magneticSnap(49.2, [25, 50, 75, 100], 1.5) === 50, "snap 50");
assert(magneticSnap(48, [25, 50, 75, 100], 1.5) === 48, "no snap");
assert(applyLightScrub(50, 40, { shift: true, trackPx: 320 }) !== applyLightScrub(50, 40, { trackPx: 320 }), "shift faster");
assert(applyLightScrub(10, 8, { alt: true, trackPx: 320 }) < 11, "alt fine");
assert(applyLightScrub(0, -80, {}) === 0, "min");
assert(applyLightScrub(100, 80, {}) === 100, "max");
assert(wheelBrightness(50, 1) === 51, "wheel +1");
assert(wheelBrightness(50, -1) === 49, "wheel -1");
assert(stepDial(42, 1, false, 1, 1000) === 43, "step 1");
assert(stepDial(42, 1, true, 1, 1000) === 52, "shift 10");

const stack = new UndoStack({ n: 1 });
stack.push("count", { n: 2 });
stack.push("count", { n: 3 });
assert(stack.undo()?.n === 2, "undo");
assert(stack.redo()?.n === 3, "redo");
assert(stack.undo()?.n === 2, "undo again");

console.log("controls tests ok");
