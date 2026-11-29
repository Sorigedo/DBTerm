export type ParsedColor = [number, number, number, number]
const clamp = (value: number, max: number) => Math.max(0, Math.min(max, value))
export function parseColor(input: string): ParsedColor | null {
  const raw = input.trim()
  const hex = raw.replace(/^#/, '')
  if (/^(?:[\da-f]{3}|[\da-f]{4}|[\da-f]{6}|[\da-f]{8})$/i.test(hex)) {
    const full = hex.length <= 4 ? hex.split('').map(value => value + value).join('') : hex
    return [parseInt(full.slice(0, 2), 16), parseInt(full.slice(2, 4), 16), parseInt(full.slice(4, 6), 16), full.length === 8 ? parseInt(full.slice(6), 16) / 255 : 1]
  }
  const rgb = /^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(?:,\s*([\d.]+)\s*)?\)$/i.exec(raw)
  if (rgb) {
    const alpha = rgb[4] === undefined ? 1 : Number(rgb[4])
    if (!Number.isFinite(alpha)) return null
    return [clamp(Number(rgb[1]), 255), clamp(Number(rgb[2]), 255), clamp(Number(rgb[3]), 255), clamp(alpha, 1)]
  }
  const hsl = /^hsla?\(\s*(-?(?:\d+(?:\.\d+)?|\.\d+))(?:deg)?\s*,\s*(\d+(?:\.\d+)?)%\s*,\s*(\d+(?:\.\d+)?)%\s*(?:,\s*([\d.]+)\s*)?\)$/i.exec(raw)
  if (!hsl) return null
  const h = ((Number(hsl[1]) % 360) + 360) % 360 / 60
  const s = clamp(Number(hsl[2]), 100) / 100
  const l = clamp(Number(hsl[3]), 100) / 100
  const a = hsl[4] === undefined ? 1 : Number(hsl[4])
  if (![h, s, l, a].every(Number.isFinite)) return null
  const c = (1 - Math.abs(2 * l - 1)) * s
  const x = c * (1 - Math.abs(h % 2 - 1))
  const m = l - c / 2
  const channels = h < 1 ? [c, x, 0] : h < 2 ? [x, c, 0] : h < 3 ? [0, c, x] : h < 4 ? [0, x, c] : h < 5 ? [x, 0, c] : [c, 0, x]
  return [...channels.map(value => Math.round((value + m) * 255)), clamp(a, 1)] as ParsedColor
}
