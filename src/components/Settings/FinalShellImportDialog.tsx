import { useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Check, FileInput, X } from 'lucide-react'
import { useAppStore } from '../../stores/appStore'
import { useGroupStore } from '../../stores/groupStore'
import { toast } from '../../stores/toastStore'
import type { ConnConfig } from '../../types'
import { parseFinalShellFiles, type FinalShellSshProfile } from '../../utils/finalshellImport'

interface Props { onClose: () => void }

export default function FinalShellImportDialog({ onClose }: Props) {
  const inputRef = useRef<HTMLInputElement>(null)
  const [rows, setRows] = useState<FinalShellSshProfile[]>([])
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [skipped, setSkipped] = useState(0)
  const [busy, setBusy] = useState(false)
  const { connections, saveConnection, loadConnections } = useAppStore()
  // 刷新连接列表可能失败并清空 store；保留本向导已成功保存的 endpoint，重试不重复创建。
  const savedEndpoints = useRef(new Set<string>())
  const selectedRows = useMemo(() => rows.filter(row => selected.has(row.id)), [rows, selected])

  async function readFiles(files: FileList | null) {
    if (!files?.length) return
    try {
      const result = await parseFinalShellFiles(files)
      setRows(result.profiles); setSkipped(result.skipped)
      setSelected(new Set(result.profiles.map(row => row.id)))
      if (!result.profiles.length) toast.warning('没有找到有效的 FinalShell SSH 会话')
    } catch (error) { toast.error(`无法解析 FinalShell 数据：${String(error)}`) }
  }

  async function doImport() {
    if (!selectedRows.length) { toast.warning('请至少选择一条会话'); return }
    setBusy(true)
    const failures: string[] = []
    const seen = new Set([...savedEndpoints.current, ...connections.filter(c => c.type === 'ssh').map(c => `${c.host}|${c.port}|${c.username ?? ''}`)])
    const groupIds = new Map<string, string>()
    const groups = useGroupStore.getState().groups
    for (const name of new Set(selectedRows.map(r => r.groupName).filter((v): v is string => !!v))) {
      groupIds.set(name, groups.find(g => g.name === name)?.id ?? useGroupStore.getState().addGroup(name))
    }
    let imported = 0, duplicates = 0
    for (const row of selectedRows) {
      const key = `${row.host}|${row.port}|${row.username}`
      if (seen.has(key)) { duplicates++; continue }
      const now = Date.now()
      const config: ConnConfig = {
        id: `finalshell-${now}-${Math.random().toString(36).slice(2)}`, name: row.name, type: 'ssh',
        host: row.host, port: row.port, username: row.username || undefined,
        useSsl: false, createdAt: now, updatedAt: now,
      }
      try {
        const saved = await saveConnection(config)
        savedEndpoints.current.add(key)
        const groupId = row.groupName ? groupIds.get(row.groupName) : undefined
        if (saved?.id && groupId) useGroupStore.getState().moveToGroup(saved.id, groupId)
        seen.add(key)
        imported++
      } catch (error) { failures.push(String(error)) }
    }
    await loadConnections(); setBusy(false)
    if (failures.length) { toast.error(`已导入 ${imported} 条，${failures.length} 条保存失败，可重试：${failures[0]}`); return }
    toast.success(`已导入 ${imported} 条 FinalShell 会话${duplicates || skipped ? `，跳过 ${duplicates + skipped} 条无效或重复记录` : ''}`)
    onClose()
  }

  const cell: React.CSSProperties = { padding: '7px 9px', fontSize: 12, borderBottom: '1px solid var(--border-subtle)', textAlign: 'left' }
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box" style={{ width: 760, maxWidth: '92vw' }} onMouseDown={e => e.stopPropagation()}>
        <div className="cdlg-head"><FileInput size={15} className="cdlg-head__icon cdlg-head__icon--info" /><span className="cdlg-head__title">FinalShell 导入</span><button className="export-dlg__close" onClick={onClose}><X size={14} /></button></div>
        <div style={{ padding: 16 }}>
          <p style={{ margin: '0 0 12px', color: 'var(--text-muted)', fontSize: 12, lineHeight: 1.55 }}>
            选择 FinalShell 数据目录或导出目录。按第三方公开解析器列出的字段读取主机、端口、用户名和分组；不读取密码或密钥库。密钥认证会话需在 DBTerm 中另行配置私钥；FinalShell 专有代理不迁移。格式基于社区逆向，不代表官方兼容承诺。
          </p>
          <input ref={inputRef} type="file" multiple hidden onChange={e => { void readFiles(e.target.files); e.currentTarget.value = '' }} />
          <button className="cdlg-btn cdlg-btn--cancel" onClick={() => { inputRef.current?.setAttribute('webkitdirectory', ''); inputRef.current?.click() }}>选择 FinalShell 会话目录</button>
          {rows.length > 0 && <>
            <div style={{ margin: '12px 0 6px', fontSize: 12, color: 'var(--text-muted)' }}>识别 {rows.length} 条 SSH 会话{skipped ? `，跳过 ${skipped} 条无效记录` : ''}；分组层级会展平为组名。</div>
            <div style={{ maxHeight: 320, overflow: 'auto', border: '1px solid var(--border-subtle)', borderRadius: 8 }}>
              <table style={{ width: '100%', borderCollapse: 'collapse' }}><thead><tr>{['', '会话', '主机', '端口', '用户', '认证', '分组'].map(label => <th key={label} style={{ ...cell, position: 'sticky', top: 0, background: 'var(--surface-2)' }}>{label}</th>)}</tr></thead>
                <tbody>{rows.map(row => <tr key={row.id} onClick={() => setSelected(prev => { const next = new Set(prev); next.has(row.id) ? next.delete(row.id) : next.add(row.id); return next })} style={{ cursor: 'pointer' }}>
                  <td style={cell}><span style={{ display: 'inline-flex', width: 15, height: 15, alignItems: 'center', justifyContent: 'center', borderRadius: 3, background: selected.has(row.id) ? 'var(--accent)' : 'var(--surface-2)', border: '1px solid var(--border)' }}>{selected.has(row.id) && <Check size={10} color="#fff" />}</span></td>
                  <td style={cell}>{row.name}{row.warning && <div style={{ color: 'var(--warning, #ea580c)', fontSize: 10 }}>{row.warning}</div>}</td><td style={cell}>{row.host}</td><td style={cell}>{row.port}</td><td style={cell}>{row.username || '—'}</td><td style={cell}>{row.auth === 'key' ? '密钥（需重新配置）' : '密码（需重新输入）'}</td><td style={cell}>{row.groupName || '—'}</td>
                </tr>)}</tbody>
              </table>
            </div>
          </>}
        </div>
        <div className="cdlg-foot"><span className="export-dlg__count">已选 {selected.size} / {rows.length}</span><button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>取消</button><button className="cdlg-btn cdlg-btn--ok" onClick={() => void doImport()} disabled={busy || !selected.size}>{busy ? '导入中…' : '导入选中'}</button></div>
      </div>
    </div>, document.body,
  )
}
