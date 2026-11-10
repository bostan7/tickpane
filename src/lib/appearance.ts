// The ranges of the settings that change how the widget looks, and what the
// pages make of them. Keep them in step with src-tauri/src/settings.rs and
// src-tauri/src/geometry.rs, which hold a value to the same limits whatever a
// page sends.

/** Glass opacity in percent: 100 is a solid colour, less lets more of the desktop through. */
export const OPACITY = { min: 20, max: 100, step: 1, normal: 60 } as const;

/** The widget's width in logical pixels. */
export const WIDTH = { min: 280, max: 800, step: 10 } as const;

export interface TextSize {
  /** In percent of the normal size. */
  percent: number;
  name: string;
}

/** The text sizes on offer. */
export const TEXT_SIZES: readonly TextSize[] = [
  { percent: 90, name: "Small" },
  { percent: 100, name: "Normal" },
  { percent: 115, name: "Large" },
  { percent: 130, name: "Larger" },
];

/**
 * The size on offer that is nearest to `percent`, so that a value written
 * into the settings file by hand still lights up one of the buttons.
 */
export function nearestTextSize(percent: number): TextSize {
  return TEXT_SIZES.reduce((best, size) => (Math.abs(size.percent - percent) < Math.abs(best.percent - percent) ? size : best));
}
