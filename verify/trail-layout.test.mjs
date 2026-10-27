import { describe, expect, it } from "vitest";
import { hardOverlap, marginFor } from "../examples/plugins/trail/index.js";

const AREA = { x: 0, y: 0, w: 1280, h: 800 };
const ICON = { w: 92, h: 112 };

describe("marginFor", () => {
  it("does not inset a path that ends well inside the screen", () => {
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 200, y: 400 }, { x: 300, y: 400 })).toBe(0);
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 400, y: 200 }, { x: 400, y: 300 })).toBe(0);
  });

  it("insets a horizontal run by half an icon at the edge it faces", () => {
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 0, y: 400 }, { x: 100, y: 400 })).toBe(56);
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 1280, y: 400 }, { x: 1180, y: 400 })).toBe(56);
  });

  it("a clamp that shifts the whole run does not need a margin", () => {
    // A vertical run beside the left edge is shifted right as a whole: no two
    // icons get closer to each other, so the path can use its full length.
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 0, y: 400 }, { x: 0, y: 500 })).toBe(0);
    // A horizontal run on the top edge is shifted down as a whole, likewise.
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 200, y: 0 }, { x: 300, y: 0 })).toBe(0);
  });

  it("insets a vertical run at the top or bottom by half a height", () => {
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 400, y: 0 }, { x: 400, y: 100 })).toBe(66);
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 400, y: 800 }, { x: 400, y: 700 })).toBe(66);
  });

  it("projects the icon's half-extent along a diagonal", () => {
    // 45° in the corner: the dominant axis is x, so clear the x edge by 56px
    // along the diagonal. The vertical clamp shifts the whole run, not a pair.
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 0, y: 0 }, { x: 100, y: 100 })).toBeCloseTo(
      56 / Math.SQRT1_2,
    );
    // Beside the left edge only x is clamped: 56 / cos(45°).
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 0, y: 400 }, { x: 100, y: 500 })).toBeCloseTo(
      56 / Math.SQRT1_2,
    );
  });

  it("a slight slope is not a reason to inset an interior run", () => {
    // A nearly horizontal path already clear of the left/right edge, with its
    // endpoints near the top, keeps its full length: the vertical clamp moves the
    // whole run down and no two icons get closer.
    expect(marginFor(AREA, ICON.w, ICON.h, { x: 200, y: 2 }, { x: 300, y: 8 })).toBe(0);
  });
});

describe("hardOverlap", () => {
  const rect = (x, y) => ({ x, y, w: 92, h: 112 });

  it("is a real intersection, not the breathing gap", () => {
    expect(hardOverlap(rect(0, 0), rect(91, 0))).toBe(true);
    expect(hardOverlap(rect(0, 0), rect(92, 0))).toBe(false);
    expect(hardOverlap(rect(0, 0), rect(0, 111))).toBe(true);
    expect(hardOverlap(rect(0, 0), rect(0, 112))).toBe(false);
    expect(hardOverlap(rect(0, 0), rect(10, 20))).toBe(true);
    expect(hardOverlap(rect(0, 0), rect(200, 200))).toBe(false);
  });
});
