import { unzipSync } from 'fflate'

export interface XshellSshProfile {
  id: string
  name: string
  host: string
  port: number
  username: string
  keyPath: string
  groupName?: string
}

type Ini = Record<string, Record<string, string>>

function decodeXshell(bytes: Uint8Array): string {
  if (bytes.length >= 2 && bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes.subarray(2))
  if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder('utf-16be').decode(bytes.subarray(2))
  if (bytes.length >= 3 && bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) return new TextDecoder('utf-8').decode(bytes.subarray(3))
  try { return new TextDecoder('utf-8', { fatal: true }).decode(bytes) }
  catch { return new TextDecoder('gbk').decode(bytes) }
}

function parseIni(source: string): Ini {
  const result: Ini = {}
  let section = ''
  for (const line of source.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    const head = line.trim().match(/^\[([^\]]+)\]$/)
    if (head) { section = head[1].trim().toUpperCase(); result[section] ??= {}; continue }
    if (!section || !line.trim() || /^\s*[;#]/.test(line)) continue
    const pair = line.match(/^\s*([^=]+?)\s*=\s*(.*)\s*$/)
    if (pair) result[section][pair[1].trim().toLowerCase()] = pair[2].trim()
  }
  return result
}

function field(ini: Ini, section: string, key: string): string {
  return ini[section]?.[key.toLowerCase()]?.trim() ?? ''
}

function profileFromBytes(bytes: Uint8Array, name: string, groupName?: string): XshellSshProfile | undefined {
  const ini = parseIni(decodeXshell(bytes))
  const connection = ini.CONNECTION
  const authentication = ini.AUTHENTICATION
  if (!connection || !authentication) return undefined
  const protocol = field(ini, 'CONNECTION', 'Protocol').toLowerCase()
  if (!['ssh', 'ssh2'].includes(protocol)) return undefined
  const host = field(ini, 'CONNECTION', 'Host')
  const portText = field(ini, 'CONNECTION', 'Port')
  const port = portText ? Number(portText) : 22
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) return undefined
  const authMethod = field(ini, 'AUTHENTICATION', 'Method').toLowerCase()
  const keyPath = /public.?key|key.?file/.test(authMethod) ? field(ini, 'AUTHENTICATION', 'UserKey') : ''
  return {
    id: `xshell-${name}-${host}-${port}`,
    name: name.replace(/\.[^.]+$/, '').split(/[\\/]/).pop() || host,
    host,
    port,
    username: field(ini, 'AUTHENTICATION', 'UserName'),
    keyPath,
    groupName: groupName?.split(/[\\/]/).filter(Boolean).join(' / '),
  }
}

export function parseXshellFile(filename: string, bytes: Uint8Array): XshellSshProfile[] {
  const MAX_FILE_BYTES = 25 * 1024 * 1024
  if (bytes.byteLength > MAX_FILE_BYTES) throw new Error('Xshell 文件超过 25 MiB，已拒绝读取')
  const lowerName = filename.toLowerCase()
  if (lowerName.endsWith('.xsh')) {
    const profile = profileFromBytes(bytes, filename)
    return profile ? [profile] : []
  }
  if (!lowerName.endsWith('.xts')) throw new Error('仅支持 Xshell .xsh 或 .xts 文件')
  // Inspect central directory before inflation so a small ZIP bomb cannot
  // allocate an unbounded decompressed archive in the renderer.
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let eocd = -1
  for (let i = Math.max(0, bytes.length - 65_557); i <= bytes.length - 22; i++) {
    if (view.getUint32(i, true) === 0x06054b50) eocd = i
  }
  if (eocd < 0) throw new Error('Xshell .xts 文件不是有效 ZIP 包')
  const entries = view.getUint16(eocd + 10, true)
  const centralSize = view.getUint32(eocd + 12, true)
  const centralOffset = view.getUint32(eocd + 16, true)
  if (entries > 10_000 || centralOffset + centralSize > eocd) throw new Error('Xshell .xts 目录无效或条目过多')
  let cursor = centralOffset
  let expanded = 0
  for (let n = 0; n < entries; n++) {
    if (cursor + 46 > bytes.length || view.getUint32(cursor, true) !== 0x02014b50) throw new Error('Xshell .xts 压缩目录损坏')
    const compressed = view.getUint32(cursor + 20, true)
    const uncompressed = view.getUint32(cursor + 24, true)
    const nameLength = view.getUint16(cursor + 28, true)
    const extraLength = view.getUint16(cursor + 30, true)
    const commentLength = view.getUint16(cursor + 32, true)
    if (uncompressed > MAX_FILE_BYTES) throw new Error('Xshell .xts 内含超过 25 MiB 的单个文件')
    expanded += uncompressed
    if (expanded > 50 * 1024 * 1024 || compressed > bytes.length) throw new Error('Xshell .xts 解压后超过 50 MiB，已拒绝读取')
    cursor += 46 + nameLength + extraLength + commentLength
  }
  const archive = unzipSync(bytes, { filter: file => !file.name.endsWith('/') })
  const files = Object.entries(archive).filter(([path]) => path.toLowerCase().endsWith('.xsh'))
  if (files.length > 10_000) throw new Error('Xshell 压缩包内会话超过 10,000 条，已拒绝导入')
  const result: XshellSshProfile[] = []
  for (const [path, content] of files) {
    if (content.byteLength > MAX_FILE_BYTES) continue
    const group = path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : undefined
    const profile = profileFromBytes(content, path, group)
    if (profile) result.push(profile)
  }
  return result
}
