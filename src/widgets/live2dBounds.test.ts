import { describe, expect, it } from "vitest";
import {
  BASE_H,
  BASE_W,
  EDGE,
  MAX_SCALE,
  MIN_SCALE,
  boxFor,
  fitInside,
  maxScaleFor,
  scaleForBox,
} from "./live2dBounds";

describe("live2dBounds", () => {
  const screen = { x: 0, y: 0, w: 1440, h: 960 };

  it("clamps zoom scale between MIN_SCALE and monitor-fitting maxScale", () => {
    expect(boxFor(0.1, screen).scale).toBe(MIN_SCALE);
    const max = maxScaleFor(screen);
    expect(max).toBeLessThanOrEqual(MAX_SCALE);
    expect(boxFor(10, screen).scale).toBe(max);
    const maxBox = boxFor(10, screen);
    expect(maxBox.w).toBeLessThanOrEqual(screen.w - EDGE * 2 + 1);
    expect(maxBox.h).toBeLessThanOrEqual(screen.h - EDGE * 2 + 1);
  });

  it("computes scaleForBox within [MIN_SCALE, MAX_SCALE]", () => {
    expect(scaleForBox(BASE_W, BASE_H)).toBe(1);
    expect(scaleForBox(BASE_W * 2, BASE_H * 2)).toBe(2);
    expect(scaleForBox(10, 10)).toBe(MIN_SCALE);
    expect(scaleForBox(10000, 10000)).toBe(MAX_SCALE);
  });

  it("nudges boxes inside positive and negative-origin monitors", () => {
    expect(fitInside({ x: 1300, y: 800 }, { w: 300, h: 400 }, screen)).toEqual({
      x: 1140,
      y: 560,
    });
    const leftScreen = { x: -1920, y: 0, w: 1920, h: 1080 };
    expect(fitInside({ x: -2000, y: -50 }, { w: 300, h: 400 }, leftScreen)).toEqual({
      x: -1920,
      y: 0,
    });
  });
});
