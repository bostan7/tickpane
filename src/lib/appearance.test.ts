import { describe, expect, it } from "vitest";
import { nearestTextSize, OPACITY, TEXT_SIZES, WIDTH } from "./appearance";

describe("appearance settings", () => {
  it("leave the widget as it has always looked when nothing is changed", () => {
    // 60% is the glass from before there was a setting.
    expect(OPACITY.normal).toBe(60);
    expect(TEXT_SIZES.some((size) => size.percent === 100 && size.name === "Normal")).toBe(true);
  });

  it("offer text sizes in order, and find the nearest one to an odd value", () => {
    const percents = TEXT_SIZES.map((size) => size.percent);
    expect(percents).toEqual([...percents].sort((a, b) => a - b));
    expect(nearestTextSize(100).name).toBe("Normal");
    expect(nearestTextSize(112).name).toBe("Large");
    expect(nearestTextSize(80).name).toBe("Small");
    expect(nearestTextSize(150).name).toBe("Larger");
  });

  it("have ranges that make sense", () => {
    expect(OPACITY.min).toBeLessThan(OPACITY.normal);
    expect(OPACITY.normal).toBeLessThan(OPACITY.max);
    expect(WIDTH.min).toBeLessThan(WIDTH.max);
    // The slider's stops must be able to land on both ends.
    expect((WIDTH.max - WIDTH.min) % WIDTH.step).toBe(0);
  });
});
