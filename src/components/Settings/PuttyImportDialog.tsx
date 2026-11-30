import { useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { FileInput, Check, X } from 'lucide-react'
import { useAppStore } from '../../stores/appStore'
import { toast } from '../../stores/toastStore'
import type { ConnConfig } from '../../types'

interface PuttySession { name: string; host: string; port: number; username: string; keyPath: string }

function decodeRegText(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer)
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes.subarray(2))
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder('utf-16be').decode(bytes.subarray(2))
  return new TextDecoder('utf-8').decode(bytes).replace(/^\uFEFF/, '')
}

function unquoteReg(value: string): string {
  return value.replace(/\\\\/g, '\\').replace(/\\"/g, '"').replace(/\\r/g, '\r').replace(/\\n/g, '\n')
}

export function parsePuttyReg(text: string): PuttySession[] {
  const sessions = new Map<string, Record<string, string>>()
  let current: Record<string, string> | null = null
  const sectionRe = /^\[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\([^\]]+)\]$/i
  for (const line of text.split(/\r?\n/)) {
    const section = line.trim().match(sectionRe)
    if (section) {
      const name = decodeURIComponent(section[1].replace(/\\([0-9a-f]{2})/gi, (_, hex: string) => `%${hex}`))
      current = {}
      sessions.set(name, current)
      continue
    }
    if (!current) continue
    const entry = line.trim().match(/^"((?:[^"\\]|\\.)*)"=(?:"((?:[^"\\]|\\.)*)"|dword:([0-9a-f]{8}))$/i)
    if (!entry) continue
    const key = unquoteReg(entry[1]).toLowerCase()
    current[key] = entry[3] ? String(Number.parseInt(entry[3], 16)) : unquoteReg(entry[2] ?? '')
  }
  return [...sessions.entries()].flatMap(([name, values]) => {
    const host = values.hostname?.trim()
    if (!host) return []
    const port = Number(values.portnumber ?? 22)
    return [{ name, host, port: Number.isInteger(port) && port > 0 && port <= 65535 ? port : 22, username: values.username?.trim() ?? '', keyPath: values.publickeyfile?.trim() ?? '' }]
  })
}

interface Props { onClose: () => void }
export default function PuttyImportDialog({ onClose }: Props) {
  const inputRef = useRef<HTMLInputElement>(null)
  const [rows, setRows] = useState<PuttySession[]>([])
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const { connections, saveConnection, loadConnections } = useAppStore()
  // 刷新连接列表可能失败并清空 store；保留本向导已成功保存的 endpoint，重试不重复创建。
  const savedEndpoints = useRef(new Set<string>())
  const selectedRows = useMemo(() => rows.filter(row => selected.has(row.name)), [rows, selected])

  async function readFile(file?: File) {
    if (!file) return
    try {
      const parsed = parsePuttyReg(decodeRegText(await file.arrayBuffer()))
      setRows(parsed)
      setSelected(new Set(parsed.map(row => row.name)))
      if (!parsed.length) toast.warning('文件中没有可导入的 PuTTY SSH 会话（需要包含 HostName）')
    } catch (error) { toast.error(`无法解析 PuTTY 注册表文件：${String(error)}`) }
  }

  async function doImport() {
    if (!selectedRows.length) { toast.warning('请至少选择一条会话'); return }
    setBusy(true)
    const failures: string[] = []
    const seen = new Set([...savedEndpoints.current, ...connections.filter(c => c.type === 'ssh').map(c => `${c.host}|${c.port}|${c.username ?? ''}`)])
    let imported = 0, skipped = 0
    for (const row of selectedRows) {
      const key = `${row.host}|${row.port}|${row.username}`
      if (seen.has(key)) { skipped++; continue }
      const now = Date.now()
      const config: ConnConfig = {
        id: `putty-${now}-${Math.random().toString(36).slice(2)}`, name: row.name, type: 'ssh',
        host: row.host, port: row.port, username: row.username || undefined, sshKeyPath: row.keyPath || undefined,
        useSsl: false, createdAt: now, updatedAt: now,
      }
      try { await saveConnection(config); savedEndpoints.current.add(key); seen.add(key); imported++ } catch (error) { failures.push(String(error)) }
    }
    await loadConnections()
    setBusy(false)
    if (failures.length) { toast.error(`已导入 ${imported} 条，${failures.length} 条保存失败，可重试：${failures[0]}`); return }
    toast.success(`已导入 ${imported} 条 PuTTY 会话${skipped ? `，跳过 ${skipped} 条重复或无效记录` : ''}`)
    onClose()
  }

  const cell: React.CSSProperties = { padding: '7px 9px', fontSize: 12, borderBottom: '1px solid var(--border-subtle)', textAlign: 'left' }
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box" style={{ width: 620, maxWidth: '90vw' }} onMouseDown={e => e.stopPropagation()}>
        <div className="cdlg-head">
          <FileInput size={15} className="cdlg-head__icon cdlg-head__icon--info" />
          <span className="cdlg-head__title">导入 PuTTY 会话（.reg）</span>
          <button className="export-dlg__close" onClick={onClose}><X size={14} /></button>
        </div>
        <div style={{ padding: 16 }}>
          <p style={{ margin: '0 0 12px', color: 'var(--text-muted)', fontSize: 12, lineHeight: 1.5 }}>
            选择 PuTTY 导出的 Windows 注册表 .reg 文件。导入主机、端口、用户名和私钥路径；密码、代理/隧道选项及分组不会迁移。
          </p>
          <input ref={inputRef} type="file" accept=".reg,text/plain" hidden onChange={e => { void readFile(e.target.files?.[0]); e.currentTarget.value = '' }} />
          <button className="cdlg-btn cdlg-btn--cancel" onClick={() => inputRef.current?.click()}>选择 .reg 文件</button>
          {rows.length > 0 && <>
            <div style={{ margin: '12px 0 6px', fontSize: 12, color: 'var(--text-muted)' }}>识别 {rows.length} 条，会话名称可作为分组名但 PuTTY 本身不提供分组结构。</div>
            <div style={{ maxHeight: 300, overflow: 'auto', border: '1px solid var(--border-subtle)', borderRadius: 8 }}>
              <table style={{ width: '100%', borderCollapse: 'collapse' }}><thead><tr>{['', '会话', '主机', '端口', '用户', '密钥'].map(label => <th key={label} style={{ ...cell, position: 'sticky', top: 0, background: 'var(--surface-2)' }}>{label}</th>)}</tr></thead>
                <tbody>{rows.map(row => <tr key={row.name} onClick={() => setSelected(prev => { const next = new Set(prev); next.has(row.name) ? next.delete(row.name) : next.add(row.name); return next })} style={{ cursor: 'pointer' }}>
                  <td style={cell}><span style={{ display: 'inline-flex', width: 15, height: 15, alignItems: 'center', justifyContent: 'center', borderRadius: 3, background: selected.has(row.name) ? 'var(--accent)' : 'var(--surface-2)', border: '1px solid var(--border)' }}>{selected.has(row.name) && <Check size={10} color="#fff" />}</span></td>
                  <td style={cell}>{row.name}</td><td style={cell}>{row.host}</td><td style={cell}>{row.port}</td><td style={cell}>{row.username || '—'}</td><td style={cell}>{row.keyPath || '—'}</td>
                </tr>)}</tbody>
              </table>
            </div>
          </>}
        </div>
        <div className="cdlg-foot">
          <span className="export-dlg__count">已选 {selected.size} / {rows.length}</span>
          <button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>取消</button>
          <button className="cdlg-btn cdlg-btn--ok" onClick={() => void doImport()} disabled={busy || !selected.size}>{busy ? '导入中…' : '导入选中'}</button>
        </div>
      </div>
    </div>, document.body,
  )
}
