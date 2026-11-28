// 日志级别着色：当输出中无 ANSI 转义码时，自动为常见日志格式注入颜色（loguru / logging / syslog 等）
const _E = '\x1b['
// 256 色固定灰：#767676（color 243），深/浅背景对比度均 ≥ 4.3:1，比 90m（brightBlack）更可靠
const _DIM = '\x1b[38;5;243m'
const LOG_COLOR_PATTERNS: [RegExp, string][] = [
  // 时间戳 → 固定中灰（不受主题 brightBlack 影响，深/浅主题均清晰可见）
  [/\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}[.,]\d+/g, _DIM],
  // 模块路径（pkg.sub.mod:func:line）→ 同灰
  [/\b(?:[a-z_]\w*\.)+[a-z_]\w*:[a-z_]\w+:\d+\b/g, _DIM],
  // [key=value] 元数据括号（request_id / user_id 等 UUID）→ 同灰
  [/\[\w[\w_]*=[\w-]+(?:\s[\w_]+=[\w-]+)*\]/g, _DIM],
  // 请求/响应方向箭头
  [/→ \[请求\]/g,                _E + '36m'],
  [/← \[响应\]/g,                _E + '32m'],
  // HTTP 方法（GET/POST/PUT/DELETE 颜色各异，便于快速识别）
  [/\bmethod=GET\b/g,             _E + '36m'],
  [/\bmethod=POST\b/g,            _E + '1;32m'],
  [/\bmethod=(?:PUT|PATCH)\b/g,   _E + '33m'],
  [/\bmethod=DELETE\b/g,          _E + '1;31m'],
  // HTTP 状态码（2xx绿 3xx青 4xx黄 5xx红）
  [/\bstatus=2\d\d\b/g,           _E + '32m'],
  [/\bstatus=3\d\d\b/g,           _E + '36m'],
  [/\bstatus=4\d\d\b/g,           _E + '1;33m'],
  [/\bstatus=5\d\d\b/g,           _E + '1;31m'],
  // API 路径 → 蓝
  [/\bpath=\/\S*/g,               _E + '34m'],
  // 管道格式（loguru: timestamp | LEVEL    | logger | message）
  [/\|\s*CRITICAL\s*\|/g, _E + '1;35m'],
  [/\|\s*ERROR\s*\|/g,    _E + '1;31m'],
  [/\|\s*WARNING\s*\|/g,  _E + '1;33m'],
  [/\|\s*SUCCESS\s*\|/g,  _E + '1;32m'],
  [/\|\s*INFO\s*\|/g,     _E + '32m'],
  [/\|\s*DEBUG\s*\|/g,    _E + '36m'],
  [/\|\s*TRACE\s*\|/g,    _DIM],
  // 冒号格式（Python logging / structlog）
  [/\bCRITICAL:\s/g,      _E + '1;35m'],
  [/\bERROR:\s/g,         _E + '1;31m'],
  [/\bWARNING:\s/g,       _E + '1;33m'],
  [/\bINFO:\s/g,          _E + '32m'],
  [/\bDEBUG:\s/g,         _E + '36m'],
]
const decoder = new TextDecoder('utf-8', { fatal: false })

export function colorizeLog(bytes: Uint8Array): string | null {
  let candidate = false
  for (let i = 0; i < bytes.length; i++) {
    const byte = bytes[i]
    if (byte === 0x1b) return null
    if (byte === 0x3a || byte === 0x3d || byte === 0x7c || byte === 0xe2) candidate = true
  }
  if (!candidate) return null
  let text = decoder.decode(bytes)
  let changed = false
  for (const [re, color] of LOG_COLOR_PATTERNS) {
    const next = text.replace(re, m => `${color}${m}\x1b[0m`)
    if (next !== text) { text = next; changed = true }
  }
  return changed ? text : null
}
