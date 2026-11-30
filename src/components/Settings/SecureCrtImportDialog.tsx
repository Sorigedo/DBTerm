import { useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Check, FileInput, X } from 'lucide-react'
import { useAppStore } from '../../stores/appStore'
import { toast } from '../../stores/toastStore'
import type { ConnConfig } from '../../types'

interface SecureCrtSession {
  id: string
  name: string
  host: string
  port: number
  username: string
  keyPath: string
}

function decodeSecureCrtValue(value: string): string {
  return value.replace(/\\([\\"'])/g, '$1').trim()
}

function parseSecureCrtIni(text: string, fileName: string): SecureCrtSession | null {
  const values = new Map<string, { value: string; kind: string }>()
  for (const line of text.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    const match = line.match(/^\s*([SD]):\s*"([^"]+)"\s*=\s*(.*?)\s*$/i)
    if (!match) continue
    const key = match[2].toLowerCase()
    if (!['protocol name', 'hostname', 'port', 'username', 'identity filename'].includes(key)) continue
    const raw = match[3].replace(/^"(.*)"$/, '$1')
    values.set(key, { value: decodeSecureCrtValue(raw), kind: match[1].toUpperCase() })
  }

  // Only import a SecureCRT SSH2 session. Other protocols and ambiguous files are ignored.
  if (values.get('protocol name')?.value.toLowerCase() !== 'ssh2') return null
  const host = values.get('hostname')?.value.trim()
  if (!host) return null

  const portEntry = values.get('port')
  const portRaw = portEntry?.value ?? '22'
  const port = portEntry?.kind === 'D' && /^[0-9a-f]{1,8}$/i.test(portRaw)
    ? Number.parseInt(portRaw, 16)
    : /^\d{1,5}$/.test(portRaw) ? Number(portRaw) : Number.NaN
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null

  return {
    id: `${fileName}:${host}:${port}:${values.get('username')?.value ?? ''}`,
    name: fileName.replace(/\.ini$/i, '') || host,
    host,
    port,
    username: values.get('username')?.value ?? '',
    keyPath: values.get('identity filename')?.value ?? '',
  }
}

interface Props { onClose: () => void }
export default function SecureCrtImportDialog({ onClose }: Props) {
  const inputRef = useRef<HTMLInputElement>(null)
  const [rows, setRows] = useState<SecureCrtSession[]>([])
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const { connections, saveConnection, loadConnections } = useAppStore()
  // 刷新连接列表可能失败并清空 store；保留本向导已成功保存的 endpoint，重试不重复创建。
  const savedEndpoints = useRef(new Set<string>())
  const selectedRows = useMemo(() => rows.filter(row => selected.has(row.id)), [rows, selected])

  async function readFiles(files: FileList | null) {
    if (!files?.length) return
    const parsed: SecureCrtSession[] = []
    for (const file of Array.from(files)) {
      try {
        const session = parseSecureCrtIni(await file.text(), file.name)
        if (session) parsed.push(session)
      } catch { /* Ignore files that cannot be read as SecureCRT text sessions. */ }
    }
    setRows(parsed)
    setSelected(new Set(parsed.map(row => row.id)))
    if (!parsed.length) toast.warning('未找到可导入的 SecureCRT SSH2 会话；请选取包含 Protocol Name=SSH2 和 Hostname 的会话 .ini 文件')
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
        id: `securecrt-${now}-${Math.random().toString(36).slice(2)}`,
        name: row.name,
        type: 'ssh',
        host: row.host,
        port: row.port,
        username: row.username || undefined,
        sshKeyPath: row.keyPath || undefined,
        useSsl: false,
        createdAt: now,
        updatedAt: now,
      }
      try { await saveConnection(config); savedEndpoints.current.add(key); seen.add(key); imported++ } catch (error) { failures.push(String(error)) }
    }
    await loadConnections()
    setBusy(false)
    if (failures.length) { toast.error(`已导入 ${imported} 条，${failures.length} 条保存失败，可重试：${failures[0]}`); return }
    toast.success(`已导入 ${imported} 条 SecureCRT 会话${skipped ? `，跳过 ${skipped} 条重复或无效记录` : ''}`)
    onClose()
  }

  const cell: React.CSSProperties = { padding: '7px 9px', fontSize: 12, borderBottom: '1px solid var(--border-subtle)', textAlign: 'left' }
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box" style={{ width: 620, maxWidth: '90vw' }} onMouseDown={e => e.stopPropagation()}>
        <div className="cdlg-head">
          <FileInput size={15} className="cdlg-head__icon cdlg-head__icon--info" />
          <span className="cdlg-head__title">导入 SecureCRT 会话（.ini）</span>
          <button className="export-dlg__close" onClick={onClose}><X size={14} /></button>
        </div>
        <div style={{ padding: 16 }}>
          <p style={{ margin: '0 0 12px', color: 'var(--text-muted)', fontSize: 12, lineHeight: 1.5 }}>
            选择 SecureCRT 导出的 SSH2 会话 .ini 文件（可多选）。仅导入主机、端口、用户名和 Identity Filename。密码、代理/跳板机、脚本、分组和其他 SecureCRT 选项不会迁移；私钥文件本身不会复制。
          </p>
          <input ref={inputRef} type="file" accept=".ini,text/plain" multiple hidden onChange={e => { void readFiles(e.target.files); e.currentTarget.value = '' }} />
          <button className="cdlg-btn cdlg-btn--cancel" onClick={() => inputRef.current?.click()}>选择会话 .ini 文件</button>
          {rows.length > 0 && <>
            <div style={{ margin: '12px 0 6px', fontSize: 12, color: 'var(--text-muted)' }}>识别 {rows.length} 条 SSH2 会话；无法识别的文件已跳过。</div>
            <div style={{ maxHeight: 300, overflow: 'auto', border: '1px solid var(--border-subtle)', borderRadius: 8 }}>
              <table style={{ width: '100%', borderCollapse: 'collapse' }}><thead><tr>{['', '会话', '主机', '端口', '用户', '密钥路径'].map(label => <th key={label} style={{ ...cell, position: 'sticky', top: 0, background: 'var(--surface-2)' }}>{label}</th>)}</tr></thead>
                <tbody>{rows.map(row => {
                  const id = row.id
                  const isSelected = selected.has(id)
                  return <tr key={id} onClick={() => setSelected(prev => { const next = new Set(prev); next.has(id) ? next.delete(id) : next.add(id); return next })} style={{ cursor: 'pointer' }}>
                    <td style={cell}><span style={{ display: 'inline-flex', width: 15, height: 15, alignItems: 'center', justifyContent: 'center', borderRadius: 3, background: isSelected ? 'var(--accent)' : 'var(--surface-2)', border: '1px solid var(--border)' }}>{isSelected && <Check size={10} color="#fff" />}</span></td>
                    <td style={cell}>{row.name}</td><td style={cell}>{row.host}</td><td style={cell}>{row.port}</td><td style={cell}>{row.username || '—'}</td><td style={cell}>{row.keyPath || '—'}</td>
                  </tr>
                })}</tbody>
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
