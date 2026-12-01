/**
 * H1 "blocks then dots" reveal for the terminal (handoffs/dither-reveal-2026-12-01/H1-SPEC.md).
 * Pure: a decoded picture in, half-block rows out. No I/O, no clock, no timers.
 * Paper is never painted (D3): off pixels are empty cells, so the terminal's own
 * background shows. Polarity follows the ink (D4).
 */
import { pixelCell, type ArtRow, type ArtSegment } from "../../cli/ui/ink-app/components/welcomeArt"

/** Looks, in order: 1-bit coarse 2x2, 1-bit, 4 grays, coarse colour, full colour. */
export const REVEAL_LEVELS = 5
export const REVEAL_STEP_MS = 300

/** The look at `ms` since the reveal started: 0 at 0, 1 at 300, 2 at 600, 3 at 900, 4 at 1200. */
export function revealLevelAt(ms: number): number {
  if (!Number.isFinite(ms) || ms < 0) return 0
  return Math.min(REVEAL_LEVELS - 1, Math.floor(ms / REVEAL_STEP_MS))
}

const BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5]

/** Bayer 4x4 threshold in (0, 1) for a pixel column x and row y. */
export function bayer(x: number, y: number): number {
  return (BAYER[(y & 3) * 4 + (x & 3)]! + 0.5) / 16
}

/** 1-bit: the pixel is ink when its tone is below the dithered threshold. */
export function bitOn(tone: number, b: number): boolean {
  return tone < 0.5 + (b - 0.5) * 0.9
}

/** Four grays, absolute (same in both themes). */
export function grayValue(lum: number, b: number): number {
  return (Math.min(3, Math.floor(lum * 3 + b)) / 3) * 225 + 20
}

function hex(n: number): string {
  return Math.max(0, Math.min(255, Math.round(n))).toString(16).padStart(2, "0")
}

function rgbHex(r: number, g: number, b: number): string {
  return `#${hex(r)}${hex(g)}${hex(b)}`
}

/**
 * Half-block rows for one look. `rgb` is `cols x (rows * 2)` pixels, RGB triplets,
 * row-major (two pixel rows per terminal row). Cell rows above `wipeRow` show the
 * next look (capped at full colour); `wipeRow` 0 shows `level` everywhere.
 */
export function revealRows(
  rgb: ArrayLike<number>,
  cols: number,
  rows: number,
  level: number,
  wipeRow: number,
  inkIsLight: boolean,
): ArtRow[] {
  const ink = inkIsLight ? "#f2f2f2" : "#1a1a1a"
  const out: ArtRow[] = []
  for (let r = 0; r < rows; r++) {
    const lv = Math.max(0, Math.min(REVEAL_LEVELS - 1, r < wipeRow ? level + 1 : level))
    const cells: ArtSegment[] = []
    for (let c = 0; c < cols; c++) {
      cells.push(
        pixelCell(paint(rgb, cols, c, r * 2, lv, ink, inkIsLight), paint(rgb, cols, c, r * 2 + 1, lv, ink, inkIsLight)),
      )
    }
    out.push(merge(cells))
  }
  return out
}

function paint(
  rgb: ArrayLike<number>,
  cols: number,
  x: number,
  y: number,
  level: number,
  ink: string,
  inkIsLight: boolean,
): string | undefined {
  // Coarse looks sample one pixel per 2x2 block.
  const coarse = level === 0 || level === 3
  const sx = coarse ? x & ~1 : x
  const sy = coarse ? y & ~1 : y
  const i = (sy * cols + sx) * 3
  const r = rgb[i] ?? 0
  const g = rgb[i + 1] ?? 0
  const b = rgb[i + 2] ?? 0
  if (level >= 3) return rgbHex(r, g, b)
  const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255
  const bay = bayer(sx, sy)
  if (level === 2) {
    const v = grayValue(lum, bay)
    return rgbHex(v, v, v)
  }
  return bitOn(inkIsLight ? 1 - lum : lum, bay) ? ink : undefined
}

function merge(cells: ArtSegment[]): ArtRow {
  const row: ArtRow = []
  for (const cell of cells) {
    const last = row[row.length - 1]
    if (last && last[1] === cell[1] && last[2] === cell[2] && last[3] === cell[3]) last[0] += cell[0]
    else row.push([...cell] as ArtSegment)
  }
  return row
}
