/** GitHub 正式发布版本按数值比较，避免 0.1.100 被当作小于 0.1.27。 */
export function isNewerRelease(tag: string, current: string): boolean {
  const parse = (value: string) => /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:\+[\w.-]+)?$/.exec(value)?.slice(1, 4).map(Number)
  const next = parse(tag)
  const installed = parse(current)
  if (!next || !installed) return false
  for (let i = 0; i < 3; i++) {
    if (next[i] !== installed[i]) return next[i] > installed[i]
  }
  return false
}
