export interface FinalShellSshProfile {
  id: string
  name: string
  host: string
  port: number
  username: string
  groupName?: string
  auth: 'password' | 'key'
  warning?: string
}

type Obj = Record<string, unknown>
const obj = (v: unknown): Obj | undefined => v !== null && typeof v === 'object' && !Array.isArray(v) ? v as Obj : undefined
const text = (v: unknown): string => typeof v === 'string' || typeof v === 'number' ? String(v).trim() : ''
const num = (v: unknown): number => { const n = Number(text(v)); return Number.isFinite(n) ? n : 0 }

/**
 * Parse a user-selected FinalShell data/export directory. This intentionally
 * reads only the third-party documented connection/folder JSON fields and
 * never reads password, proxy credentials, or the private-key store.
 */
export async function parseFinalShellFiles(files: Iterable<File>): Promise<{ profiles: FinalShellSshProfile[]; skipped: number }> {
  const all = [...files]
  if (!all.length) throw new Error('所选目录为空')
  if (all.length > 10_000) throw new Error('文件超过 10,000 个，已拒绝导入')
  const totalBytes = all.reduce((n, f) => n + f.size, 0)
  if (totalBytes > 50 * 1024 * 1024) throw new Error('所选目录超过 50 MiB，已拒绝读取')

  const folders = new Map<string, { name: string; parent: string; deleted: boolean }>()
  const conns: { file: File; rel: string; dir: string }[] = []
  for (const file of all) {
    const parts = (file.webkitRelativePath || file.name).replace(/\\/g, '/').split('/').filter(Boolean)
    // A FinalShell data directory stores records under conn/. Exports omit
    // conn/ and folder.json, with directory names carrying group names.
    const connAt = parts.lastIndexOf('conn')
    const relParts = connAt >= 0 ? parts.slice(connAt + 1) : parts.slice(1)
    if (!relParts.length) continue
    const base = relParts[relParts.length - 1]
    const dir = relParts.slice(0, -1).join('/')
    if (base === 'folder.json' && file.size <= 1024 * 1024) {
      try {
        const f = obj(JSON.parse(await file.text()))
        const id = text(f?.id), name = text(f?.name)
        if (id && name) folders.set(id, { name, parent: text(f?.parent_id), deleted: num(f?.delete_time) !== 0 })
      } catch { /* Ignore malformed folder metadata; directory names remain available. */ }
    } else if (base.toLowerCase().endsWith('_connect_config.json')) {
      if (file.size > 1024 * 1024) continue
      conns.push({ file, rel: relParts.join('/'), dir })
    }
  }
  if (!conns.length) throw new Error('未找到 *_connect_config.json；请选择 FinalShell 数据目录或导出的会话目录')

  const groupPath = (id: string, fallback: string) => {
    if (!id || id === 'root') id = fallback
    const chain: string[] = [], seen = new Set<string>()
    while (id && id !== 'root' && folders.has(id) && !seen.has(id) && seen.size < 32) {
      seen.add(id)
      const folder = folders.get(id)!
      if (!folder.deleted && folder.name) chain.unshift(folder.name)
      id = folder.parent
    }
    if (chain.length) return chain.join(' / ')
    return fallback.split('/').filter(Boolean).join(' / ') || undefined
  }

  const profiles: FinalShellSshProfile[] = []
  let skipped = 0
  for (const { file, rel, dir } of conns) {
    let raw: unknown
    try { raw = JSON.parse(await file.text()) } catch { skipped++; continue }
    const rows = Array.isArray(raw) ? raw : [raw]
    for (const value of rows) {
      const c = obj(value)
      if (!c || num(c.conection_type) !== 100 || num(c.delete_time) !== 0) { skipped++; continue }
      const host = text(c.host), port = c.port === undefined || c.port === '' ? 22 : num(c.port)
      if (!host || !Number.isInteger(port) || port < 1 || port > 65535) { skipped++; continue }
      const auth = num(c.authentication_type) === 2 || (!!text(c.secret_key_id) && num(c.authentication_type) !== 1) ? 'key' : 'password'
      profiles.push({
        id: `finalshell-${text(c.id) || rel}-${profiles.length}`,
        name: text(c.name) || host,
        host, port, username: text(c.user_name),
        groupName: groupPath(text(c.parent_id), dir), auth,
        warning: text(c.proxy_id) ? '此会话配置了 FinalShell 专有代理，代理不会迁移' : undefined,
      })
    }
  }
  return { profiles, skipped }
}
