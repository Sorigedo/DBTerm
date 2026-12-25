import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { Archive, Download, Eye, Upload, X } from 'lucide-react'
import './remote-files.css'

type Entry = { name: string; path: string; isDir: boolean }

export function useFileSelection<T extends Entry>(entries: T[]) {
  const [paths, setPaths] = useState(new Set<string>())
  const anchor = useRef<string | null>(null)
  const items = useMemo(() => entries.filter(e => paths.has(e.path)), [entries, paths])
  const clear = useCallback(() => { anchor.current = null; setPaths(new Set()) }, [])
  const all = () => {
    anchor.current = entries[0]?.path ?? null
    setPaths(new Set(entries.map(e => e.path)))
  }
  const select = (entry: Entry, event: React.MouseEvent) => {
    const from = entries.findIndex(e => e.path === anchor.current)
    const to = entries.findIndex(e => e.path === entry.path)
    const additive = event.ctrlKey || event.metaKey
    const next = additive ? new Set(paths) : new Set<string>()
    if (event.shiftKey && from >= 0) {
      for (const e of entries.slice(Math.min(from, to), Math.max(from, to) + 1)) next.add(e.path)
    } else {
      anchor.current = entry.path
      if (next.has(entry.path)) next.delete(entry.path)
      else next.add(entry.path)
    }
    setPaths(next)
  }
  const keyDown = (e: React.KeyboardEvent) => {
    if ((e.target as HTMLElement).closest('input, textarea, [contenteditable=true]')) return
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'a') all()
    else if (e.key === 'Escape') clear()
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  return { paths, items, all, clear, select, keyDown, total: entries.length }
}

export function FileActions({ selection, transfer, archive, preview, disabled }: {
  selection: ReturnType<typeof useFileSelection>
  transfer: () => void
  archive?: (server: boolean) => void
  preview: (path: string) => void
  disabled: boolean
}) {
  const { items, total, all, clear } = selection
  const full = total > 0 && items.length === total
  return <div className="remote-actions">
    <label title="全选当前目录（Ctrl / ⌘ + A）">
      <input type="checkbox" aria-label="全选当前目录" checked={full} disabled={!total || disabled}
        ref={el => { if (el) el.indeterminate = items.length > 0 && !full }}
        onChange={() => full ? clear() : all()} />
      {items.length ? items.length + ' / ' + total : '全选'}
    </label>
    <button disabled={disabled || items.length !== 1 || items[0].isDir} onClick={() => preview(items[0].path)}><Eye size={13}/>查看</button>
    <button disabled={disabled || !items.length} onClick={transfer}>{archive ? <Download size={13}/> : <Upload size={13}/>}{archive ? '下载' : '上传'}</button>
    {archive && <>
      <button disabled={disabled || !items.length} onClick={() => archive(true)} title="在服务器当前目录生成 tar.gz"><Archive size={13}/>打包</button>
      <button disabled={disabled || !items.length} onClick={() => archive(false)} title="远端压缩后直接保存到左侧本地目录">压缩下载</button>
    </>}
  </div>
}

export function FilePreview({ id, path, close }: { id?: string; path: string; close: () => void }) {
  const [text, setText] = useState<string>()
  const [error, setError] = useState('')
  useEffect(() => {
    let stale = false
    invoke<string>(id ? 'read_remote_file' : 'preview_local_text', id ? { id, path } : { path }).then(value => {
      if (stale) return
      if (value.includes('\0')) setError('不支持预览二进制文件')
      else setText(value)
    }).catch(e => { if (!stale) setError(String(e)) })
    return () => { stale = true }
  }, [id, path])
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const el = dialog.current!
    el.showModal()
    return () => el.close()
  }, [])
  return createPortal(<dialog className="remote-preview" ref={dialog} onCancel={close} aria-label="文件预览">
    <div className="ssh-panel__header">
      <span title={path} className="file-row__name">只读 · {path}</span>
      <button className="ssh-panel__btn" aria-label="关闭预览" onClick={close}><X size={15}/></button>
    </div>
    {error ? <div className="panel-error">{error}</div> :
      <textarea aria-label="文件内容" readOnly spellCheck={false} value={text ?? '正在读取…'} />}
  </dialog>, document.body)
}
