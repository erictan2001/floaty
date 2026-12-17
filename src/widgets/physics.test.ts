import { describe, expect, it } from "vitest";
import { stepBody, supportGone, type BodyState, type WorldBounds } from "./physics";

const SCREEN: WorldBounds = { x: 0, y: 0, w: 1440, h: 960 };

function makeBody(overrides: Partial<BodyState> = {}): BodyState {
  return {
    x: 200,
    y: 40,
    vx: 0,
    vy: 0,
    w: 92,
    h: 112,
    restTime: 0,
    restingOn: null,
    bounces: 0,
    ...overrides,
  };
}

describe("physics", () => {
  it("falls under gravity, bounces on the floor, and settles within bounded steps even at high restitution", () => {
    let body = makeBody({ y: 40 });
    let impacts = 0;
    let settled = false;
    for (let i = 0; i < 600; i++) {
      const out = stepBody({
        body,
        gravity: 2600,
        restitution: 0.95,
        bounds: SCREEN,
        others: [],
        dt: 1 / 60,
      });
      impacts += out.impacts;
      body = { ...body, ...out };
      if (out.settled) {
        settled = true;
        break;
      }
    }
    expect(settled).toBe(true);
    expect(impacts).toBeGreaterThan(0);
    expect(impacts).toBeLessThanOrEqual(6);
    expect(body.y).toBeCloseTo(SCREEN.h - body.h - 6, 1);
  });

  it("lands and settles on top of another icon without vibrating off", () => {
    const base = { id: "app-1", x: 200, y: SCREEN.h - 112 - 6, w: 92, h: 112 };
    let body = makeBody({ x: 200, y: 300 });
    let settled = false;
    for (let i = 0; i < 400; i++) {
      const out = stepBody({
        body,
        gravity: 2600,
        restitution: 0.45,
        bounds: SCREEN,
        others: [base],
        dt: 1 / 60,
      });
      body = { ...body, ...out };
      if (out.settled) {
        settled = true;
        break;
      }
    }
    expect(settled).toBe(true);
    expect(body.restingOn).toBe("app-1");
    expect(body.y).toBeCloseTo(base.y - body.h, 1);
    expect(supportGone({ x: body.x, y: body.y, w: body.w, h: body.h }, [base])).toBe(false);
    // Moving the support away reports supportGone = true
    expect(supportGone({ x: body.x, y: body.y, w: body.w, h: body.h }, [{ ...base, x: 600 }])).toBe(
      true,
    );
  });

  it("clamps inside left/right walls and negative-origin secondary monitors", () => {
    const leftMonitor: WorldBounds = { x: -1920, y: 0, w: 1920, h: 1080 };
    const out = stepBody({
      body: makeBody({ x: -1950, y: 100, vx: -500 }),
      gravity: 0,
      restitution: 0.5,
      bounds: leftMonitor,
      others: [],
      dt: 1 / 60,
    });
    expect(out.x).toBe(leftMonitor.x);
    expect(out.vx).toBeGreaterThanOrEqual(0);
  });
});
