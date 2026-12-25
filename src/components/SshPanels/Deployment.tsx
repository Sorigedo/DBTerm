import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { Bookmark, GitCompare, X } from 'lucide-react'

type Pair = { localDir: string; remoteDir: string }
type Change = { path: string; kind: 'new' | 'modified' | 'remote' | 'conflict'; local: string | null; remote: string | null }
type Report = { equal: number; excluded: number; changes: Change[] }
type Props = Pair & { id: string; ready: boolean; navigate: (pair: Pair) => void; refresh: () => void }
const labels = { new: '新增', modified: '内容不同', remote: '仅远程', conflict: '类型冲突或链接' }
const canUpload = (change: Change) => change.kind === 'new' || change.kind === 'modified'
const defaults = '.git, .env, .env.*, node_modules, .DS_Store, *.log, *.pem, *.key'

export function Deployment(props: Props) {
  const [mode, setMode] = useState<'compare' | 'saved' | null>(null)
  return <>
    <button className="fm-mode" disabled={!props.ready} onClick={() => setMode('compare')} aria-label="比较目录" data-tip="比较目录与增量上传">
      <GitCompare size={14}/><span>比较目录</span>
    </button>
    <button className="fm-mode" onClick={() => setMode('saved')} aria-label="目录收藏" data-tip="收藏本地与远程目录">
      <Bookmark size={14}/><span>收藏</span>
    </button>
    {mode && <DeploymentDialog {...props} mode={mode} close={() => setMode(null)} />}
  </>
}

function DeploymentDialog({ id, localDir, remoteDir, ready, navigate, refresh, mode, close }:
  Props & { mode: 'compare' | 'saved'; close: () => void }) {
  const [pair] = useState({ localDir, remoteDir })
  const key = 'ssh-directory-pairs-' + id
  const ruleKey = 'ssh-deploy-rules-' + id
  const [saved, setSaved] = useState<Pair[]>(() => {
    try {
      const value = JSON.parse(localStorage.getItem(key) ?? '[]')
      return Array.isArray(value) ? value.filter(p => typeof p?.localDir === 'string' && typeof p?.remoteDir === 'string') : []
    } catch { return [] }
  })
  const [rules, setRules] = useState(() => localStorage.getItem(ruleKey) ?? defaults)
  const [report, setReport] = useState<Report>()
  const [checked, setChecked] = useState(new Set<string>())
  const [busy, setBusy] = useState('')
  const [notice, setNotice] = useState('')
  const [confirm, setConfirm] = useState(false)
  const [page, setPage] = useState(0)
  const job = useRef<string | null>(null)
  const stop = () => {
    const transferId = job.current
    job.current = null
    if (transferId) invoke('cancel_sftp_transfer', { transferId }).catch(() => {})
  }
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const el = dialog.current!
    el.showModal()
    return () => { stop(); el.close() }
  }, [])
  const updateSaved = (next: Pair[]) => {
    try { localStorage.setItem(key, JSON.stringify(next)); setSaved(next) }
    catch { setNotice('保存目录收藏失败，请检查本地存储空间') }
  }
  const compare = async () => {
    if (job.current) return
    const transferId = crypto.randomUUID()
    job.current = transferId
    setBusy('正在递归比较文件内容…')
    setReport(undefined)
    setPage(0)
    setNotice('')
    setConfirm(false)
    try {
      const result = await invoke<Report>('compare_ssh_directories', {
        id, ...pair, transferId, rules: rules.split(/[,，\n]/).map(s => s.trim()).filter(Boolean),
      })
      if (job.current !== transferId) return
      setReport(result)
      setChecked(new Set(result.changes.filter(canUpload).map(c => c.path)))
      localStorage.setItem(ruleKey, rules)
    } catch (e) {
      setNotice(job.current ? String(e) : '比较已取消')
    } finally {
      if (!job.current) setNotice('比较已取消')
      job.current = null
      setBusy('')
    }
  }
  const eligible = report?.changes.filter(canUpload) ?? []
  const upload = async () => {
    if (job.current) return
    const items = eligible.filter(c => checked.has(c.path))
    let completed = 0
    setConfirm(false)
    setNotice('')
    try {
      for (const change of items) {
        const transferId = crypto.randomUUID()
        job.current = transferId
        setBusy('正在上传 ' + (completed + 1) + ' / ' + items.length + ' · ' + change.path)
        await invoke('upload_ssh_change', { id, ...pair, change, transferId })
        completed++
        if (!job.current) break
      }
      setNotice((completed === items.length ? '上传完成' : '上传已停止') + '，已上传 ' + completed + ' 个文件')
    } catch (e) {
      setNotice('已上传 ' + completed + ' 个文件，停止于 ' + items[completed].path + '。' + String(e))
    } finally {
      job.current = null
      setReport(undefined)
      setBusy('')
      if (completed) refresh()
    }
  }
  const title = mode === 'saved' ? '目录收藏' : '比较目录与增量上传'
  return createPortal(<dialog className="remote-preview deploy-dialog" ref={dialog} aria-label={title}
    onCancel={e => { e.preventDefault(); if (!busy) close() }}>
    <div className="ssh-panel__header">
      <strong>{title}</strong>
      <button disabled={!!busy} className="ssh-panel__btn" onClick={close} aria-label="关闭对话框"><X size={15}/></button>
    </div>
    <div className="deploy-path">本地　{pair.localDir}<br/>远程　{pair.remoteDir}</div>
    {mode === 'saved' ? <>
      <div className="deploy-controls">
        <button disabled={!ready || saved.some(p => p.localDir === pair.localDir && p.remoteDir === pair.remoteDir)}
          onClick={() => updateSaved([pair, ...saved])}>收藏当前目录对</button>
      </div>
      <div className="deploy-list">
        {!saved.length && <p>此连接还没有收藏。收藏后可同时打开本地项目和远程站点。</p>}
        {saved.map((p, i) => <div key={i} className="deploy-controls">
          <button className="deploy-pair" onClick={() => { navigate(p); close() }}>{p.localDir} → {p.remoteDir}</button>
          <button onClick={() => updateSaved(saved.filter((_, n) => i !== n))}>移除</button>
        </div>)}
      </div>
    </> : <>
      <label>部署排除规则（逗号分隔，按各级名称匹配，支持开头或结尾的 *）
        <input value={rules} disabled={!!busy || confirm} onChange={e => { setRules(e.target.value); setReport(undefined) }}/>
      </label>
      <div className="deploy-controls">
        <button onClick={compare} disabled={!!busy || confirm}>{report ? '重新比较' : '开始比较'}</button>
        <span>比较会读取同名文件内容。规则仅用于增量上传。</span>
      </div>
      {report && <>
        <div className="deploy-controls">
          <label><input type="checkbox" checked={!!eligible.length && checked.size === eligible.length} disabled={!eligible.length || confirm}
            onChange={e => setChecked(new Set(e.target.checked ? eligible.map(c => c.path) : []))}/> 全部可上传项</label>
          <span>相同 {report.equal} · 排除 {report.excluded} · 差异 {report.changes.length}</span>
        </div>
        <div className="deploy-list">
          {!report.changes.length && <p>没有发现文件差异。</p>}
          {report.changes.slice(page * 100, (page + 1) * 100).map(c => <label key={c.path}>
            <input type="checkbox" checked={checked.has(c.path)} disabled={!canUpload(c) || confirm} onChange={() => {
              const next = new Set(checked)
              if (next.has(c.path)) next.delete(c.path)
              else next.add(c.path)
              setChecked(next)
            }}/>
            <span>{labels[c.kind]}</span>{c.path}
          </label>)}
        </div>
        <div className="deploy-controls">
          {report.changes.length > 100 && <>
            <button disabled={!page} onClick={() => setPage(page - 1)}>上一页</button>
            {page + 1} / {Math.ceil(report.changes.length / 100)}
            <button disabled={(page + 1) * 100 >= report.changes.length} onClick={() => setPage(page + 1)}>下一页</button>
          </>}
          {confirm ? <>
            <span>将上传 {checked.size} 项，覆盖其中 {eligible.filter(c => checked.has(c.path) && c.kind === 'modified').length} 个远程文件。</span>
            <button onClick={() => setConfirm(false)}>返回</button>
            <button className="deploy-primary" onClick={upload}>确认上传</button>
          </> : <button className="deploy-primary" disabled={!checked.size} onClick={() => setConfirm(true)}>增量上传（{checked.size}）</button>}
        </div>
      </>}
    </>}
    {busy && <div className="deploy-controls"><span>{busy}</span><button onClick={stop}>停止</button></div>}
    {notice && <p role="status">{notice}</p>}
  </dialog>, document.body)
}
