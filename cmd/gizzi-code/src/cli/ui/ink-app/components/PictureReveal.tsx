import * as React from 'react'
import { Box, Text, useInput } from '../ink'
import { useAnimationFrame } from '../ink/hooks/use-animation-frame'
import { useSettings } from '../hooks/useSettings'
import { useTheme } from './design-system/ThemeProvider'
import chalk from '@/shared/util/chalk'
import { dotMode } from '@/shared/util/dot-progress'
import { REVEAL_LEVELS, REVEAL_STEP_MS, revealRows } from '@/shared/util/dither-reveal'
import { getImageProcessor } from '../tools/FileReadTool/imageProcessor'
import type { ArtRow } from './welcomeArt'

/** Largest reveal: 40 columns by 20 cell rows (two pixel rows per cell). */
const MAX_COLS = 40
const MAX_ROWS = 20
const WIPE_MS = 250
const HOLD_MS = 800
const END_MS = (REVEAL_LEVELS - 1) * REVEAL_STEP_MS + WIPE_MS + HOLD_MS

export type RevealPicture = { rgb: Uint8Array; cols: number; rows: number }

/** How the picture plays: truecolor TTYs only; anything else is text only. */
export function revealPlayback(reducedMotion: boolean): 'animate' | 'static' | 'none' {
  if (chalk.level !== 3) return 'none'
  const env = process.env
  if (!process.stdout.isTTY || (env.NO_COLOR ?? '') !== '' || env.TERM === 'dumb') return 'none'
  return dotMode(reducedMotion) === 'animate' ? 'animate' : 'static'
}

/** Decode a saved PNG to RGB, at most 40 x 20 cells. Null on any failure. */
export async function decodePicture(png: Buffer): Promise<RevealPicture | null> {
  try {
    const sharp = await getImageProcessor()
    const meta = await sharp(png).metadata()
    if (!meta.width || !meta.height) return null
    const scale = Math.min(MAX_COLS / meta.width, (MAX_ROWS * 2) / meta.height)
    const cols = Math.max(1, Math.min(MAX_COLS, Math.round(meta.width * scale)))
    const rows = Math.max(1, Math.min(MAX_ROWS, Math.round((meta.height * scale) / 2)))
    // The processor type has no raw(); sharp and the native module both do.
    const resized = sharp(png).resize(cols, rows * 2, { fit: 'fill' }) as unknown as {
      raw(): { toBuffer(): Promise<Buffer> }
    }
    const data = await resized.raw().toBuffer()
    const channels = Math.round(data.length / (cols * rows * 2))
    if (channels < 3 || channels > 4 || data.length !== cols * rows * 2 * channels) return null
    if (channels === 3) return { rgb: new Uint8Array(data), cols, rows }
    const rgb = new Uint8Array(cols * rows * 2 * 3)
    for (let i = 0, j = 0; i < data.length; i += 4, j += 3) {
      rgb[j] = data[i]!
      rgb[j + 1] = data[i + 1]!
      rgb[j + 2] = data[i + 2]!
    }
    return { rgb, cols, rows }
  } catch {
    return null
  }
}

function ArtRows({ rows }: { rows: ArtRow[] }): React.ReactNode {
  return rows.map((segments, i) => (
    <Text key={i}>
      {segments.map(([t, color, bg, inverse], j) => (
        <Text key={j} color={color || undefined} backgroundColor={bg} inverse={inverse}>
          {t}
        </Text>
      ))}
    </Text>
  ))
}

/**
 * Plays the H1 reveal (blocks, dots, grays, colour) over a picture, then calls
 * onDone. Any key skips. Static: one full-colour thumbnail for a short hold.
 */
export function PictureReveal({
  picture,
  animate,
  onDone,
}: {
  picture: RevealPicture
  animate: boolean
  onDone: () => void
}): React.ReactNode {
  const [themeName] = useTheme()
  const inkIsLight = !String(themeName).startsWith('light')
  const [ref, time] = useAnimationFrame(animate ? 33 : null)
  const [start] = React.useState(() => time)
  const elapsed = animate ? Math.max(0, time - start) : END_MS
  const doneRef = React.useRef(false)
  const finish = React.useCallback(() => {
    if (doneRef.current) return
    doneRef.current = true
    onDone()
  }, [onDone])

  useInput(() => finish())
  React.useEffect(() => {
    if (animate) {
      if (elapsed >= END_MS) finish()
      return
    }
    const timer = setTimeout(finish, HOLD_MS)
    return () => clearTimeout(timer)
  }, [animate, elapsed, finish])

  const level = Math.min(REVEAL_LEVELS - 1, Math.floor(elapsed / REVEAL_STEP_MS))
  const phase = elapsed - level * REVEAL_STEP_MS
  const wipeRow = level === 0 ? 0 : Math.floor(Math.min(1, phase / WIPE_MS) * picture.rows)
  const rows = revealRows(picture.rgb, picture.cols, picture.rows, Math.max(0, level - 1), wipeRow, inkIsLight)
  // Level 0 has no previous look: show it whole.
  const shown = level === 0 ? revealRows(picture.rgb, picture.cols, picture.rows, 0, 0, inkIsLight) : rows
  return (
    <Box ref={ref} flexDirection="column" paddingLeft={2}>
      <ArtRows rows={shown} />
    </Box>
  )
}
