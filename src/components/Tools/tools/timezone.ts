export type TimePrecision = 'minute' | 'second' | 'millisecond'
export type TimestampUnit = 'seconds' | 'milliseconds'

const formatters = new Map<string, Intl.DateTimeFormat>()
function formatter(zone: string) {
  let fmt = formatters.get(zone)
  if (!fmt) {
    fmt = new Intl.DateTimeFormat('en-CA', {
      timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit',
      hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
    })
    if (formatters.size >= 32) formatters.delete(formatters.keys().next().value!)
    formatters.set(zone, fmt)
  }
  return fmt
}

function partsAt(ms: number, zone: string): number[] {
  const parts = formatter(zone).formatToParts(ms)
  return ['year', 'month', 'day', 'hour', 'minute', 'second'].map(key => Number(parts.find(p => p.type === key)?.value))
}
function wallEpoch(parts: number[]): number {
  const date = new Date(0)
  date.setUTCFullYear(parts[0], parts[1] - 1, parts[2])
  date.setUTCHours(parts[3], parts[4], parts[5], parts[6] ?? 0)
  return date.getTime()
}
export function offsetMinutes(ms: number, zone: string): number {
  return Math.round((wallEpoch(partsAt(ms, zone)) - Math.floor(ms / 1000) * 1000) / 60000)
}
export function zoneOffsetLabel(ms: number, zone: string): string {
  const offset = offsetMinutes(ms, zone)
  const absolute = Math.abs(offset)
  return 'UTC' + (offset >= 0 ? '+' : '−') + String(Math.floor(absolute / 60)).padStart(2, '0') + ':' + String(absolute % 60).padStart(2, '0')
}
export function formatZonedTime(ms: number, zone: string, precision: TimePrecision = 'second'): string {
  const [year, month, day, hour, minute, second] = partsAt(ms, zone)
  const pad = (n: number, size = 2) => String(n).padStart(size, '0')
  return pad(year, 4) + '-' + pad(month) + '-' + pad(day) + ' ' + pad(hour) + ':' + pad(minute)
    + (precision !== 'minute' ? ':' + pad(second) : '')
    + (precision === 'millisecond' ? '.' + pad(((ms % 1000) + 1000) % 1000, 3) : '')
}
export function parseTimestamp(text: string, unit: TimestampUnit): number {
  if (!/^-?\d+(?:\.\d+)?$/.test(text.trim())) throw Error('请输入有效的数字时间戳')
  const negative = text.trim().startsWith('-')
  const [whole, fraction = ''] = text.trim().replace(/^-/, '').split('.')
  const magnitude = unit === 'seconds'
    ? Number(whole) * 1000 + Number(fraction.slice(0, 3).padEnd(3, '0'))
    : Number(whole)
  if (!Number.isSafeInteger(magnitude) || magnitude > 8640000000000000) throw Error('时间戳超出可转换范围')
  return magnitude === 0 ? 0 : negative ? -magnitude : magnitude
}

/** 当地墙上时间可对应 0、1 或 2 个时刻；不默默移动夏令时空缺或重叠时间。 */
export function parseZonedTime(text: string, zone: string): number[] {
  const match = /^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,3}))?)?$/.exec(text.trim())
  if (!match) throw Error('格式：YYYY-MM-DD HH:mm[:ss[.SSS]]，时区请在下拉框选择')
  const target = [...match.slice(1, 6).map(Number), Number(match[6] ?? 0), Number((match[7] ?? '').padEnd(3, '0'))]
  const guess = wallEpoch(target)
  const check = new Date(guess)
  const normalized = [check.getUTCFullYear(), check.getUTCMonth() + 1, check.getUTCDate(), check.getUTCHours(), check.getUTCMinutes(), check.getUTCSeconds(), check.getUTCMilliseconds()]
  if (target[0] < 1 || normalized.some((v, i) => v !== target[i])) throw Error('日期或时间无效，请检查年月日及时间范围')
  const offsets = new Set<number>()
  for (let hours = -48; hours <= 48; hours += 6) offsets.add(offsetMinutes(guess + hours * 3600000, zone))
  const candidates = [...offsets].map(offset => guess - offset * 60000)
    .filter(ms => partsAt(ms, zone).every((v, i) => v === target[i]))
    .sort((a, b) => a - b)
  if (!candidates.length) throw Error('该时区因夏令时或时区调整不存在此时间，请选择其他时间')
  return candidates
}

export const COMMON_ZONES: Record<string, string> = {
  UTC: 'UTC · 协调世界时', 'Asia/Shanghai': '北京时间 · 上海', 'Asia/Hong_Kong': '香港',
  'Asia/Tokyo': '东京', 'Asia/Singapore': '新加坡', 'Asia/Seoul': '首尔', 'Asia/Kolkata': '印度 · 加尔各答',
  'Asia/Dubai': '迪拜', 'Europe/London': '伦敦', 'Europe/Paris': '巴黎', 'Europe/Berlin': '柏林',
  'America/New_York': '纽约', 'America/Chicago': '芝加哥', 'America/Denver': '丹佛',
  'America/Los_Angeles': '洛杉矶', 'America/Sao_Paulo': '圣保罗', 'Australia/Sydney': '悉尼', 'Pacific/Auckland': '奥克兰',
}
export function timezoneItems() {
  const intl = Intl as typeof Intl & { supportedValuesOf?: (key: string) => string[] }
  const all = intl.supportedValuesOf?.('timeZone') ?? []
  const local = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
  return [...new Set(['UTC', local, ...Object.keys(COMMON_ZONES), ...all])].map(value => ({
    value, label: (COMMON_ZONES[value] ?? value) + (value === local ? '（当地）' : '') + (COMMON_ZONES[value] && value !== 'UTC' ? ' · ' + value : ''),
  }))
}
