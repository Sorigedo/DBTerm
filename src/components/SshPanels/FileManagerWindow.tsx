import { FileList } from './FileList'
import { Deployment } from './Deployment'
import { FileActions, FilePreview, useFileSelection } from './FileActions'
import { detachFiles, dockFiles, originParams } from './fileDock'
import { PanelBottom, PanelRight, Minimize2, Maximize2 } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  ArrowLeft, ArrowRight, ChevronDown, ChevronRight, Copy, Download, Folder, FolderDown, FolderInput,
  FolderOpen, Home, Info, Loader2, Monitor, RefreshCw, Server, Upload, X, File,
  Trash2, Edit3, Shield, FolderPlus,
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { formatBytes } from '../../utils/format'
import { shouldCloseFileMenuFromTarget } from './fileManagerMenu'

type Side = 'local' | 'remote'

interface FileEntry {
  name: string
  path: string
  isDir: boolean
  size: number
  modified: string
  permissions: string
}

interface Transfer {
  id: string
  type: 'upload' | 'download' | 'archive'
  filename: string
  status: 'progress' | 'done' | 'error'
  message?: string
  transferred?: number
  total?: number
  source?: string
  target?: string
  startedAt?: number
  finishedAt?: number
  finalElapsed?: number
  finalSpeed?: number
}

interface Props {
  connId: string
  initialLocalPath?: string
  initialRemotePath?: string
  dock?: 'bottom' | 'right'
  onToggleDock?: () => void
  onCompact?: (path: string) => void
  onClose?: () => void
}

interface MenuItem {
  label?: string
  icon?: React.ReactNode
  danger?: boolean
  separator?: boolean
  onClick?: () => void
}

interface CtxMenu {
  x: number
  y: number
  items: MenuItem[]
}

interface ConfirmState {
  title: string
  desc: string
  okText: string
  danger?: boolean
  onOk: () => void | Promise<void>
}

interface InputState {
  title: string
  desc?: string
  value: string
  placeholder?: string
  okText?: string
  validate?: (value: string) => string | null
  onOk: (value: string) => void | Promise<void>
}

interface FileDrag {
  side: Side
  entry: FileEntry
  startX: number
  startY: number
  started: boolean
}

const formatSize = formatBytes

function joinRemote(base: string, name: string): string {
  return base === '/' ? `/${name}` : `${base.replace(/\/$/, '')}/${name}`
}

function localParent(path: string): string {
  const normalized = path.replace(/\\/g, '/')
  const drive = normalized.match(/^[A-Za-z]:/)
  const root = drive ? `${drive[0]}/` : '/'
  const parts = normalized.split('/').filter(Boolean)
  if (drive) parts.shift()
  if (parts.length <= 1) return root
  return `${root}${parts.slice(0, -1).join('/')}`
}

function remoteParent(path: string): string {
  const parts = path.split('/').filter(Boolean)
  return parts.length > 1 ? `/${parts.slice(0, -1).join('/')}` : '/'
}

function localRoot(path: string): string {
  const normalized = path.replace(/\\/g, '/')
  const drive = normalized.match(/^[A-Za-z]:/)
  return drive ? `${drive[0]}/` : '/'
}

function localHome(path: string): string | null {
  const normalized = path.replace(/\\/g, '/')
  const drive = normalized.match(/^[A-Za-z]:/)
  if (drive) {
    const parts = normalized.split('/').filter(Boolean)
    return parts.length >= 3 && parts[1].toLowerCase() === 'users'
      ? `${drive[0]}/Users/${parts[2]}`
      : null
  }
  const parts = normalized.split('/').filter(Boolean)
  if (parts.length >= 2 && parts[0] === 'Users') return `/Users/${parts[1]}`
  if (parts.length >= 2 && parts[0] === 'home') return `/home/${parts[1]}`
  return null
}

function localPathsFromDataTransfer(dt: DataTransfer | null): string[] {
  if (!dt) return []
  const paths: string[] = []
  for (const file of Array.from(dt.files)) {
    const p = (file as File & { path?: string }).path
    if (p) paths.push(p)
  }
  return paths
}

function fileBaseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

function siblingPath(path: string, name: string): string {
  const slash = path.lastIndexOf('/')
  const backslash = path.lastIndexOf('\\')
  const idx = Math.max(slash, backslash)
  return idx >= 0 ? `${path.slice(0, idx + 1)}${name}` : name
}

function joinLocal(base: string, name: string): string {
  const sep = base.includes('\\') && !base.includes('/') ? '\\' : '/'
  return `${base.replace(/[\\/]+$/, '')}${sep}${name}`
}

function entryKind(entry: FileEntry): string {
  return entry.isDir ? '文件夹' : '文件'
}

function formatTransferElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms))
  const seconds = Math.floor(total / 1000)
  const msPart = total % 1000
  return `${seconds}s ${msPart}ms`
}

function ContextMenu({ menu, onClose }: { menu: CtxMenu; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose()
    }
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [onClose])

  const w = 240
  const h = menu.items.length * 32 + 10
  const x = menu.x + w > window.innerWidth ? menu.x - w : menu.x
  const y = menu.y + h > window.innerHeight ? menu.y - h : menu.y

  return createPortal(
    <div
      ref={ref}
      className="fm-ctx-menu"
      style={{ left: x, top: y }}
      onPointerDownCapture={(e) => e.stopPropagation()}
      onMouseDown={(e) => e.stopPropagation()}
    >
      {menu.items.map((item, i) => item.separator ? (
        <div key={i} className="fm-ctx-menu__sep" />
      ) : (
        <button
          key={i}
          className={`fm-ctx-menu__item${item.danger ? ' fm-ctx-menu__item--danger' : ''}`}
          onClick={() => { item.onClick?.(); onClose() }}
        >
          {item.icon && <span className="fm-ctx-menu__icon">{item.icon}</span>}
          <span>{item.label}</span>
        </button>
      ))}
    </div>,
    document.body,
  )
}

export default function FileManagerWindow({ connId, initialLocalPath, initialRemotePath, dock, onToggleDock, onCompact, onClose }: Props) {
  const [returning, setReturning] = useState(false)
  const [localPath, setLocalPath] = useState('')
  const [remotePath, setRemotePath] = useState(initialRemotePath || '/')
  const [remoteStartPath, setRemoteStartPath] = useState(initialRemotePath || '/')
  const [localEntries, setLocalEntries] = useState<FileEntry[]>([])
  const [remoteEntries, setRemoteEntries] = useState<FileEntry[]>([])
  const [localLoading, setLocalLoading] = useState(false)
  const [remoteLoading, setRemoteLoading] = useState(false)
  const [error, setError] = useState('')
  const [dragOver, setDragOver] = useState<Side | null>(null)
  const [transfers, setTransfers] = useState<Transfer[]>([])
  const [, setTick] = useState(0)
  const [ctxMenu, setCtxMenu] = useState<CtxMenu | null>(null)
  const [dragPreview, setDragPreview] = useState<{ side: Side; name: string; x: number; y: number } | null>(null)
  const [picker, setPicker] = useState<{ side: Side; left: number; top: number; width: number } | null>(null)
  const local = useFileSelection(localEntries)
  const remote = useFileSelection(remoteEntries)
  const [preview, setPreview] = useState<{ side: Side; path: string } | null>(null)
  const localDir = useRef('')
  const remoteDir = useRef('')
  const [confirm, setConfirm] = useState<ConfirmState | null>(null)
  const [inputDialog, setInputDialog] = useState<InputState | null>(null)
  const [infoEntry, setInfoEntry] = useState<{ side: Side; entry: FileEntry | null } | null>(null)
  const dragRef = useRef<FileDrag | null>(null)
  const localRequestRef = useRef(0)
  const remoteRequestRef = useRef(0)
  useEffect(() => () => {
    localRequestRef.current++
    remoteRequestRef.current++
  }, [connId])

  const addTransfer = (t: Transfer) => setTransfers(prev => [...prev, { ...t, startedAt: t.startedAt ?? Date.now() }])
  const removeTransfer = (id: string) => setTransfers(prev => prev.filter(t => t.id !== id))
  const finishTransfer = useCallback((id: string, status: 'done' | 'error', message?: string) => {
    const finishedAt = Date.now()
    setTransfers(prev => prev.map(t => {
      if (t.id !== id) return t
      const startedAt = t.startedAt ?? finishedAt
      const finalElapsed = Math.max(0, finishedAt - startedAt)
      const transferred = t.transferred ?? 0
      const finalSpeed = finalElapsed > 0 ? transferred / (finalElapsed / 1000) : 0
      return { ...t, status, message, finishedAt, finalElapsed, finalSpeed }
    }))
  }, [])

  useEffect(() => {
    if (!transfers.some(t => t.status === 'progress')) return
    const iv = window.setInterval(() => setTick(v => v + 1), 250)
    return () => window.clearInterval(iv)
  }, [transfers])

  const loadLocal = useCallback(async (p: string) => {
    const request = ++localRequestRef.current
    localDir.current = ''
    local.clear()
    setLocalLoading(true)
    setError('')
    try {
      const list = await invoke<FileEntry[]>('list_local_files', { path: p })
      if (request !== localRequestRef.current) return
      setLocalPath(p)
      setLocalEntries(list)
      localDir.current = p
    } catch (e) {
      if (request !== localRequestRef.current) return
      setError(String(e))
      setLocalEntries([])
    } finally {
      if (request === localRequestRef.current) setLocalLoading(false)
    }
  }, [])

  const loadRemote = useCallback(async (p: string) => {
    const request = ++remoteRequestRef.current
    remoteDir.current = ''
    remote.clear()
    setRemoteLoading(true)
    setError('')
    try {
      const list = await invoke<FileEntry[]>('list_files', { id: connId, path: p })
      if (request !== remoteRequestRef.current) return
      if (list.some(entry => !entry.name || entry.name === '.' || entry.name === '..' || entry.name.includes('/'))) {
        throw new Error('远端目录包含非法文件名')
      }
      setRemotePath(p)
      setRemoteEntries(list)
      remoteDir.current = p
    } catch (e) {
      if (request !== remoteRequestRef.current) return
      setError(String(e))
      setRemoteEntries([])
    } finally {
      if (request === remoteRequestRef.current) setRemoteLoading(false)
    }
  }, [connId, remote.clear])

  useEffect(() => {
    let stale = false
    const start = initialLocalPath || (!dock && originParams.get('localPath'))
    const localStart = start ? Promise.resolve(start) : invoke<string>('get_local_start_path')
    localStart
      .then(path => { if (!stale) loadLocal(path) })
      .catch(e => { if (!stale) setError(String(e)) })
    return () => { stale = true }
  }, [loadLocal, initialLocalPath, dock != null])

  useEffect(() => {
    let stale = false
    if (initialRemotePath) {
      setRemoteStartPath(initialRemotePath)
      loadRemote(initialRemotePath)
    } else {
      invoke<{ path: string; warning: string | null }>('get_file_start_path', { id: connId })
        .then(r => {
          if (stale) return
          const startPath = r.path || '/'
          setRemoteStartPath(startPath)
          loadRemote(startPath)
          if (r.warning) setError(r.warning)
        })
        .catch(() => { if (!stale) loadRemote('/') })
    }
    return () => { stale = true }
  }, [connId, initialRemotePath, loadRemote])

  useEffect(() => {
    let unlisten: (() => void) | null = null
    let stale = false
    import('@tauri-apps/api/event').then(({ listen }) =>
      listen<{ id: string; transferId: string; transferred: number; total: number; done: boolean; error: string | null }>(
        'sftp:progress',
        (ev) => {
          if (ev.payload.id !== connId) return
          setTransfers(prev => prev.map(t => {
            if (t.id !== ev.payload.transferId) return t
            if (ev.payload.done && ev.payload.error) return { ...t, status: 'error', message: ev.payload.error }
            return { ...t, transferred: ev.payload.transferred, total: ev.payload.total || t.total }
          }))
        },
      ).then(fn => { if (stale) fn(); else unlisten = fn }),
    )
    return () => { stale = true; unlisten?.() }
  }, [connId])

  const uploadPath = async (path: string, batch = false, directory = false) => {
    const filename = fileBaseName(path)
    const target = joinRemote(remotePath, filename)
    const tid = `ul-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
    addTransfer({ id: tid, type: 'upload', filename, status: 'progress', transferred: 0, source: path, target })
    try {
      if (directory) await invoke('upload_dir', { id: connId, remoteBase: remotePath, localPath: path, transferId: tid })
      else await invoke('upload_file_path', { id: connId, remotePath: target, localPath: path, transferId: tid })
      finishTransfer(tid, 'done', `已上传至：${remotePath}`)
      if (!batch && remoteDir.current === remotePath) loadRemote(remotePath)
    } catch (e) {
      const msg = String(e)
      if (!directory && (msg.includes('只支持上传单个文件') || msg.includes('Is a directory') || msg.includes('目录'))) {
        try {
          await invoke('upload_dir', { id: connId, remoteBase: remotePath, localPath: path, transferId: tid })
          finishTransfer(tid, 'done', `已上传至：${target}`)
          if (!batch && remoteDir.current === remotePath) loadRemote(remotePath)
          return
        } catch (dirErr) {
          finishTransfer(tid, 'error', String(dirErr))
          return
        }
      }
      finishTransfer(tid, 'error', msg)
    }
  }

  const downloadEntry = async (entry: FileEntry) => {
    if (!localPath) return
    const tid = `dl-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
    const target = `${localPath.replace(/\/$/, '')}/${entry.name}`
    addTransfer({
      id: tid,
      type: 'download',
      filename: entry.isDir ? `${entry.name}/` : entry.name,
      status: 'progress',
      transferred: 0,
      total: entry.size,
      source: entry.path,
      target,
    })
    try {
      const cmd = entry.isDir ? 'download_dir_to' : 'download_file_to'
      const local = await invoke<string>(cmd, { id: connId, remotePath: entry.path, localDir: localPath, transferId: tid })
      finishTransfer(tid, 'done', `已保存到：${local}`)
    } catch (e) {
      finishTransfer(tid, 'error', String(e))
    }
  }

  const transfer = (side: Side, items: FileEntry[]) => {
    if (!items.length || localLoading || remoteLoading) return
    if (!localDir.current || !remoteDir.current) {
      setError('请先打开有效的本地目录和远程目录')
      return
    }
    if (items.some(e => !e.name || e.name === '.' || e.name === '..' || /[\\/]/.test(e.name))) {
      setError('文件名含不支持的路径分隔符，请单独处理')
      return
    }
    const upload = side === 'local'
    const target = upload ? remotePath : localPath
    const existing = new Set((upload ? remoteEntries : localEntries).map(e => e.name.toLowerCase()))
    const conflicts = items.filter(item => existing.has(item.name.toLowerCase()))
    const request = upload ? remoteRequestRef : localRequestRef
    const version = request.current
    const run = async () => {
      setConfirm(null)
      if (request.current !== version) { setError('目标目录已变化，请重新选择'); return }
      for (const entry of items) {
        if (upload) await uploadPath(entry.path, true, entry.isDir)
        else await downloadEntry(entry)
      }
      if (request.current === version) {
        if (upload) loadRemote(target)
        else loadLocal(target)
      }
    }
    if (conflicts.length) {
      setConfirm({ title: '目标目录存在同名项', desc: target + ' 中有 ' + conflicts.length + ' 个同名项，继续可能覆盖文件或合并目录。', okText: '继续传输', danger: true, onOk: run })
    } else void run()
  }

  const archive = async (server: boolean) => {
    if (!remoteDir.current || (!server && !localDir.current)) {
      setError('请先打开有效的目标目录')
      return
    }
    const request = server ? remoteRequestRef : localRequestRef
    const version = request.current
    const tid = 'archive-' + crypto.randomUUID()
    const filename = (server ? '远程打包' : '压缩下载') + ' · ' + remote.items.length + ' 项'
    addTransfer({ id: tid, type: server ? 'archive' : 'download', filename, status: 'progress',
      transferred: 0, source: remotePath, target: server ? remotePath : localPath })
    try {
      const saved = await invoke<string>('create_ssh_archive', {
        id: connId, directory: remotePath, names: remote.items.map(e => e.name),
        localDir: server ? null : localPath, transferId: tid,
      })
      finishTransfer(tid, 'done', '已保存到：' + saved)
      if (request.current === version) {
        if (server) loadRemote(remotePath)
        else loadLocal(localPath)
      }
    } catch (e) {
      finishTransfer(tid, 'error', String(e))
    }
  }

  const pickUpload = async (directory: boolean) => {
    const picked = await open({ multiple: !directory, directory, title: directory ? '选择要上传的文件夹' : '选择要上传的文件' })
    if (!picked) return
    const paths = Array.isArray(picked) ? picked : [picked]
    for (const p of paths) uploadPath(p)
  }

  const pickLocalDir = async () => {
    const picked = await open({ multiple: false, directory: true, title: '选择本地目录' })
    if (typeof picked === 'string') loadLocal(picked)
  }

  const handleDrop = (side: Side, e: React.DragEvent) => {
    e.preventDefault()
    setDragOver(null)
    if (side === 'remote') {
      const paths = localPathsFromDataTransfer(e.dataTransfer)
      if (paths.length) paths.forEach(path => uploadPath(path))
    }
  }

  const cancelTransfer = (tid: string) => {
    invoke('cancel_sftp_transfer', { transferId: tid }).catch(() => {})
  }

  const copyPath = (path: string) => {
    navigator.clipboard.writeText(path).catch(() => {})
  }

  const refreshSide = (side: Side) => {
    if (side === 'local') loadLocal(localPath)
    else loadRemote(remotePath)
  }

  const deleteEntry = (side: Side, entry: FileEntry) => {
    setConfirm({
      title: `删除${entryKind(entry)}`,
      desc: `确认删除"${entry.name}"？${entry.isDir ? '文件夹及其所有内容' : '该文件'}将被永久删除，无法恢复。`,
      okText: '删除',
      danger: true,
      onOk: async () => {
        setConfirm(null)
        try {
          if (side === 'local') await invoke('delete_local_file', { path: entry.path })
          else await invoke('delete_file', { id: connId, path: entry.path })
          refreshSide(side)
        } catch (e) {
          setError(String(e))
        }
      },
    })
  }

  const renameEntry = (side: Side, entry: FileEntry) => {
    setInputDialog({
      title: `重命名${entryKind(entry)}`,
      desc: entry.path,
      value: entry.name,
      placeholder: '新名称',
      okText: '重命名',
      validate: (value) => {
        if (!value.trim()) return '名称不能为空'
        if (value.includes('/') || value.includes('\\')) return '名称不能包含路径分隔符'
        return null
      },
      onOk: async (value) => {
        const name = value.trim()
        const nextPath = siblingPath(entry.path, name)
        setInputDialog(null)
        try {
          if (side === 'local') await invoke('rename_local_file', { from: entry.path, to: nextPath })
          else await invoke('rename_file', { id: connId, from: entry.path, to: nextPath })
          refreshSide(side)
        } catch (e) {
          setError(String(e))
        }
      },
    })
  }

  const createDir = (side: Side) => {
    setInputDialog({
      title: `新建${side === 'local' ? '本地' : '远程'}文件夹`,
      desc: side === 'local' ? localPath : remotePath,
      value: '',
      placeholder: '文件夹名称',
      okText: '创建',
      validate: (value) => {
        if (!value.trim()) return '名称不能为空'
        if (value.includes('/') || value.includes('\\')) return '名称不能包含路径分隔符'
        return null
      },
      onOk: async (value) => {
        const base = side === 'local' ? localPath : remotePath
        const target = side === 'local' ? joinLocal(base, value.trim()) : joinRemote(base, value.trim())
        setInputDialog(null)
        try {
          if (side === 'local') await invoke('create_local_dir', { path: target })
          else await invoke('create_dir', { id: connId, path: target })
          refreshSide(side)
        } catch (e) {
          setError(String(e))
        }
      },
    })
  }

  const chmodEntry = (entry: FileEntry) => {
    setInputDialog({
      title: '修改远程权限',
      desc: `${entry.name} · 当前 ${entry.permissions || '-'}`,
      value: '',
      placeholder: '如 644 / 755',
      okText: '应用',
      validate: (value) => /^[0-7]{3,4}$/.test(value.trim()) ? null : '权限必须是 3-4 位八进制数字',
      onOk: async (value) => {
        setInputDialog(null)
        try {
          await invoke('chmod_file', { id: connId, path: entry.path, mode: value.trim() })
          loadRemote(remotePath)
        } catch (e) {
          setError(String(e))
        }
      },
    })
  }

  const buildMenuItems = (side: Side, entry: FileEntry | null): MenuItem[] => {
    if (!entry) {
      return side === 'local'
        ? [
            { label: '新建文件夹', icon: <FolderPlus size={12} />, onClick: () => createDir('local') },
            { label: '选择本地目录', icon: <FolderOpen size={12} />, onClick: pickLocalDir },
            { separator: true },
            { label: '刷新', icon: <RefreshCw size={12} />, onClick: () => loadLocal(localPath) },
            { label: '复制当前路径', icon: <Copy size={12} />, onClick: () => copyPath(localPath) },
          ]
        : [
            { label: '上传文件', icon: <Upload size={12} />, onClick: () => pickUpload(false) },
            { label: '上传文件夹', icon: <FolderDown size={12} />, onClick: () => pickUpload(true) },
            { label: '新建文件夹', icon: <FolderPlus size={12} />, onClick: () => createDir('remote') },
            { separator: true },
            { label: '刷新', icon: <RefreshCw size={12} />, onClick: () => loadRemote(remotePath) },
            { label: '复制当前路径', icon: <Copy size={12} />, onClick: () => copyPath(remotePath) },
          ]
    }
    const selected = side === 'local' ? local : remote
    if (selected.items.length > 1 && selected.paths.has(entry.path)) {
      return [
        { label: (side === 'local' ? '上传' : '下载') + '所选 ' + selected.items.length + ' 项', icon: side === 'local' ? <Upload size={12}/> : <Download size={12}/>, onClick: () => transfer(side, selected.items) },
        ...(side === 'remote' ? [{ label: '在远程打包', onClick: () => archive(true) }, { label: '压缩下载', onClick: () => archive(false) }] : []),
      ]
    }
    if (side === 'local') {
      return [
        ...(!entry.isDir ? [{ label: '查看文件', onClick: () => setPreview({ side, path: entry.path }) }] : []),
        { label: entry.isDir ? '打开文件夹' : '上传到远程', icon: entry.isDir ? <FolderInput size={12} /> : <Upload size={12} />, onClick: () => entry.isDir ? loadLocal(entry.path) : transfer('local', [entry]) },
        ...(entry.isDir ? [{ label: '上传到远程', icon: <Upload size={12} />, onClick: () => transfer('local', [entry]) }] : []),
        { label: '查看信息/大小', icon: <Info size={12} />, onClick: () => setInfoEntry({ side, entry }) },
        { separator: true },
        { label: '重命名', icon: <Edit3 size={12} />, onClick: () => renameEntry(side, entry) },
        { label: '复制名称', icon: <Copy size={12} />, onClick: () => copyPath(entry.name) },
        { label: '复制路径', icon: <Copy size={12} />, onClick: () => copyPath(entry.path) },
        { separator: true },
        { label: '删除', icon: <Trash2 size={12} />, danger: true, onClick: () => deleteEntry(side, entry) },
      ]
    }
    return [
      ...(!entry.isDir ? [{ label: '查看文件', onClick: () => setPreview({ side, path: entry.path }) }] : []),
      { label: entry.isDir ? '打开文件夹' : '下载到本地', icon: entry.isDir ? <FolderInput size={12} /> : <Download size={12} />, onClick: () => entry.isDir ? loadRemote(entry.path) : transfer('remote', [entry]) },
      ...(entry.isDir ? [{ label: '下载到本地', icon: <Download size={12} />, onClick: () => transfer('remote', [entry]) }] : []),
      { label: '查看信息/大小', icon: <Info size={12} />, onClick: () => setInfoEntry({ side, entry }) },
      { separator: true },
      { label: '重命名', icon: <Edit3 size={12} />, onClick: () => renameEntry(side, entry) },
      { label: '修改权限', icon: <Shield size={12} />, onClick: () => chmodEntry(entry) },
      { label: '复制名称', icon: <Copy size={12} />, onClick: () => copyPath(entry.name) },
      { label: '复制路径', icon: <Copy size={12} />, onClick: () => copyPath(entry.path) },
      { separator: true },
      { label: '删除', icon: <Trash2 size={12} />, danger: true, onClick: () => deleteEntry(side, entry) },
    ]
  }

  const openCtxMenu = (e: React.MouseEvent, side: Side, entry: FileEntry | null) => {
    e.preventDefault()
    e.stopPropagation()
    setCtxMenu({ x: e.clientX, y: e.clientY, items: buildMenuItems(side, entry) })
  }

  const moveInto = (side: Side, items: FileEntry[], folder: string) => {
    if (items.some(e => e.path === folder)) return
    const here = side === 'local'
    setConfirm({
      title: '移动到文件夹', desc: '将 ' + items.length + ' 项移入 ' + folder + '，源目录将不再保留这些项目。',
      okText: '移动',
      onOk: async () => {
        setConfirm(null)
        let moved = 0
        try {
          const list = await invoke<FileEntry[]>(here ? 'list_local_files' : 'list_files',
            here ? { path: folder } : { id: connId, path: folder })
          const existing = new Set(list.map(e => e.name.toLowerCase()))
          for (const item of items) {
            if (existing.has(item.name.toLowerCase())) throw new Error('目标已有同名项：' + item.name)
            existing.add(item.name.toLowerCase())
            if (here && item.path !== item.path.trim()) throw new Error('路径首尾含空格，无法安全移动')
          }
          for (const item of items) {
            if (here) await invoke('rename_local_file', { from: item.path, to: joinLocal(folder, item.name) })
            else await invoke('rename_file', { id: connId, from: item.path, to: joinRemote(folder, item.name) })
            moved++
          }
          refreshSide(side)
        } catch (e) {
          if (moved) await (here ? loadLocal(localPath) : loadRemote(remotePath))
          setError('已移动 ' + moved + ' 项，操作停止。' + String(e))
        }
      },
    })
  }

  const stopDrag = useRef<(() => void) | null>(null)
  useEffect(() => () => stopDrag.current?.(), [connId])
  const clearFileDrag = useCallback(() => {
    dragRef.current = null
    setDragPreview(null)
    setDragOver(null)
    document.body.classList.remove('file-dragging')
  }, [])

  const handleFilePointerDown = (side: Side, entry: FileEntry, e: React.PointerEvent) => {
    if (e.button !== 0) return
    if ((e.target as HTMLElement).closest('button, input, textarea')) return
    e.preventDefault()
    e.stopPropagation()
    stopDrag.current?.()
    const selection = side === 'local' ? local : remote
    const items = selection.paths.has(entry.path) ? selection.items : [entry]
    const drag: FileDrag = { side, entry, startX: e.clientX, startY: e.clientY, started: false }
    dragRef.current = drag
    const onMove = (ev: PointerEvent) => {
      const cur = dragRef.current
      if (!cur) return
      if (!cur.started) {
        if (Math.abs(ev.clientX - cur.startX) < 5 && Math.abs(ev.clientY - cur.startY) < 5) return
        cur.started = true
        document.body.classList.add('file-dragging')
      }
      const el = document.elementFromPoint(ev.clientX, ev.clientY) as HTMLElement | null
      const pane = el?.closest<HTMLElement>('[data-fm-side]')?.dataset.fmSide as Side | undefined
      setDragOver(pane === side ? null : pane ?? null)
      setDragPreview({ side: cur.side, name: items.length > 1 ? items.length + ' 项' : cur.entry.name, x: ev.clientX, y: ev.clientY })
    }
    const onUp = (ev: PointerEvent) => {
      stopDrag.current = null
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onCancel)
      const cur = dragRef.current
      if (!cur) return
      const started = cur.started
      const el = document.elementFromPoint(ev.clientX, ev.clientY) as HTMLElement | null
      const pane = el?.closest<HTMLElement>('[data-fm-side]')?.dataset.fmSide as Side | undefined
      clearFileDrag()
      if (!started || !pane) return
      if (pane !== cur.side) transfer(cur.side, items)
      else {
        const folder = el?.closest<HTMLElement>('[data-folder]')?.dataset.folder
        if (folder) moveInto(side, items, folder)
      }
    }
    const onCancel = () => {
      stopDrag.current = null
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onCancel)
      clearFileDrag()
    }
    stopDrag.current = onCancel
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onCancel)
  }

  const now = Date.now()

  return (
    <div
      className={dock ? "fm-window fm-docked" : "fm-window"}
      onPointerDownCapture={(e) => {
        if (shouldCloseFileMenuFromTarget(e.target as Element | null)) setCtxMenu(null)
      }}
    >
      {preview && <FilePreview id={preview.side === 'remote' ? connId : undefined} path={preview.path} close={() => setPreview(null)} />}
      <div className="fm-window__titlebar" data-tauri-drag-region={dock ? undefined : true}>
        <div className="fm-window__title"><FolderOpen size={15} />文件管理</div>
        <div style={{display: 'flex', alignItems: 'center', gap: 4}}>
          <Deployment id={connId} localDir={localPath} remoteDir={remotePath}
            ready={!!localDir.current && !!remoteDir.current && !localLoading && !remoteLoading}
            navigate={pair => { loadLocal(pair.localDir); loadRemote(pair.remoteDir) }}
            refresh={() => { if (remoteDir.current === remotePath) loadRemote(remotePath) }} />
          {!dock && originParams.has('origin') && (
            <button className="fm-mode" disabled={returning || transfers.some(t => t.status === 'progress')}
              onClick={() => {
                setReturning(true)
                dockFiles(connId, remotePath, localPath).catch(e => { setError(String(e)); setReturning(false) })
              }}><Minimize2 size={14} />{returning ? '正在收回…' : '收回面板'}</button>
          )}
          {dock && <>
            <button className="fm-mode" onClick={() => onCompact?.(remotePath)}>单栏编辑</button>
            <button className="ssh-panel__btn" onClick={onToggleDock} aria-label={dock === 'bottom' ? '移到右侧' : '移到底部'} data-tip={dock === 'bottom' ? '移到右侧' : '移到底部'}>
              {dock === 'bottom' ? <PanelRight size={14}/> : <PanelBottom size={14}/>}
            </button>
            <button className="ssh-panel__btn" aria-label="独立窗口" data-tip="独立窗口" onClick={() => detachFiles(connId, remotePath, localPath).then(onClose).catch(e => setError(String(e)))}><Maximize2 size={14}/></button>
          </>}
          <button className="ssh-panel__btn" onClick={onClose ?? (() => getCurrentWindow().close())} data-tip="关闭">
            <X size={14} />
          </button>
        </div>
      </div>

      {error && <div className="panel-error" style={{ margin: 8 }}>{error}</div>}

      <div className="fm-dual">
        <FilePane
          side="local"
          title="本地"
          Icon={Monitor}
          path={localPath}
          entries={localEntries}
          loading={localLoading}
          dragOver={dragOver === 'local'}
          onDrop={handleDrop}
          onRefresh={() => loadLocal(localPath)}
          onUp={() => loadLocal(localParent(localPath))}
          onPath={loadLocal}
          onPickDir={pickLocalDir}
          onOpen={(entry) => entry.isDir ? loadLocal(entry.path) : setPreview({ side: 'local', path: entry.path })}
          onContextMenu={openCtxMenu}
          onDragState={setDragOver}
          onFilePointerDown={handleFilePointerDown}
          onOpenPicker={(anchor) => setPicker({ side: 'local', ...anchor })}
          selection={local}
          actions={<FileActions selection={local} disabled={localLoading || remoteLoading || !localPath}
            transfer={() => transfer('local', local.items)}
            preview={path => setPreview({ side: 'local', path })} />}
        />
        <div className="fm-transfer-column">
          <button
            className="fm-transfer-btn"
            disabled={!local.items.length || localLoading || remoteLoading}
            onClick={() => transfer('local', local.items)}
            data-tip="传到远程"
          >
            <ArrowRight size={16} />
          </button>
          <button
            className="fm-transfer-btn"
            disabled={!remote.items.length || localLoading || remoteLoading}
            onClick={() => transfer('remote', remote.items)}
            data-tip="传到本地"
          >
            <ArrowLeft size={16} />
          </button>
        </div>
        <FilePane
          side="remote"
          title="远程"
          Icon={Server}
          path={remotePath}
          entries={remoteEntries}
          loading={remoteLoading}
          dragOver={dragOver === 'remote'}
          onDrop={handleDrop}
          onRefresh={() => loadRemote(remotePath)}
          onUp={() => loadRemote(remoteParent(remotePath))}
          onPath={loadRemote}
          onOpen={(entry) => entry.isDir ? loadRemote(entry.path) : setPreview({ side: 'remote', path: entry.path })}
          onContextMenu={openCtxMenu}
          onDragState={setDragOver}
          onFilePointerDown={handleFilePointerDown}
          onOpenPicker={(anchor) => setPicker({ side: 'remote', ...anchor })}
          selection={remote}
          actions={<FileActions selection={remote} disabled={localLoading || remoteLoading || !localPath}
            transfer={() => transfer('remote', remote.items)} archive={archive}
            preview={path => setPreview({ side: 'remote', path })} />}
        />
      </div>

      {transfers.length > 0 && (
        <div className="transfer-table fm-transfer-table">
          <div className="transfer-table__head">
            <span>类型</span>
            <span>文件</span>
            <span>进度</span>
            <span>速度</span>
            <span>耗时</span>
            <span>源 / 目标</span>
            <span />
          </div>
          {transfers.map(t => {
            const startedAt = t.startedAt ?? Date.now()
            const endedAt = t.finishedAt ?? now
            const elapsed = Math.max(0, endedAt - startedAt)
            const pct = t.status === 'progress' && t.total && t.total > 0
              ? Math.min(100, Math.floor((t.transferred ?? 0) / t.total * 100))
              : null
            const transferred = t.transferred ?? 0
            const speed = t.status === 'progress'
              ? (elapsed > 0 ? transferred / (elapsed / 1000) : 0)
              : (t.finalSpeed ?? (elapsed > 0 ? transferred / (elapsed / 1000) : 0))
            const speedText = speed > 0 ? `${formatBytes(Math.round(speed))}/s` : '—'
            const timeText = formatTransferElapsed(t.finalElapsed ?? elapsed)
            return (
              <div key={t.id} className={`transfer-table__row transfer-table__row--${t.status}`}>
                <span className={`transfer-table__chip transfer-table__chip--${t.type}`}>{t.type === 'archive' ? '打包' : t.type === 'upload' ? '上传' : '下载'}</span>
                <span className="transfer-table__name" title={t.filename}>{t.filename}</span>
                <span className="transfer-table__progress">
                  <span className="transfer-table__msg" title={t.message}>
                    {t.status === 'progress'
                      ? t.type === 'archive' ? '正在远程打包…' : pct === null ? formatBytes(transferred)
                        : `${pct}% · ${formatBytes(transferred)} / ${formatBytes(t.total ?? 0)}`
                      : t.message}
                  </span>
                  {t.status === 'progress' && (
                    <div className="transfer-bar">
                      <div
                        className={`transfer-bar__fill${pct === null ? ' transfer-bar__fill--indeterminate' : ''}`}
                        style={pct !== null ? { width: `${pct}%` } : undefined}
                      />
                    </div>
                  )}
                </span>
                <span className="transfer-table__speed">{speedText}</span>
                <span className="transfer-table__time">{timeText}</span>
                <div className="transfer-table__paths">
                  <button className="transfer-table__pathBtn" onClick={() => t.source && copyPath(t.source)} title={t.source ?? '—'}>
                    <span className="transfer-table__pathLabel">源</span>
                    <span className="transfer-table__pathText">{t.source ?? '—'}</span>
                    <Copy size={11} />
                  </button>
                  <button className="transfer-table__pathBtn" onClick={() => t.target && copyPath(t.target)} title={t.target ?? '—'}>
                    <span className="transfer-table__pathLabel">目标</span>
                    <span className="transfer-table__pathText">{t.target ?? '—'}</span>
                    <Copy size={11} />
                  </button>
                </div>
                <button className="transfer-item__close" disabled={t.type === 'archive' && t.status === 'progress'}
                  title={t.type === 'archive' && t.status === 'progress' ? '正在等待服务器完成打包' : t.status === 'progress' ? '取消传输' : '移除记录'}
                  onClick={() => t.status === 'progress' ? cancelTransfer(t.id) : removeTransfer(t.id)}>
                  <X size={11} />
                </button>
              </div>
            )
          })}
        </div>
      )}

      {ctxMenu && <ContextMenu menu={ctxMenu} onClose={() => setCtxMenu(null)} />}
      {dragPreview && (
        <div
          className="fm-drag-preview"
          style={{ transform: `translate3d(${dragPreview.x + 12}px, ${dragPreview.y + 12}px, 0)` }}
        >
          {dragPreview.side === 'local' ? <Upload size={12} /> : <Download size={12} />}
          <span>{dragPreview.name}</span>
        </div>
      )}
      {picker && (
        <LocationPickerDropdown
          side={picker.side}
          currentPath={picker.side === 'local' ? localPath : remotePath}
          remoteStartPath={remoteStartPath}
          connId={connId}
          anchor={picker}
          onClose={() => setPicker(null)}
          onConfirm={async (path) => {
            setPicker(null)
            if (picker.side === 'local') await loadLocal(path)
            else await loadRemote(path)
          }}
        />
      )}
      {confirm && (
        <ConfirmActionDialog
          state={confirm}
          onClose={() => setConfirm(null)}
        />
      )}
      {inputDialog && (
        <InputActionDialog
          state={inputDialog}
          onClose={() => setInputDialog(null)}
        />
      )}
      {infoEntry && (
        <FileInfoDialog
          side={infoEntry.side}
          entry={infoEntry.entry}
          onClose={() => setInfoEntry(null)}
        />
      )}
    </div>
  )
}

function ConfirmActionDialog({ state, onClose }: { state: ConfirmState; onClose: () => void }) {
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box" onMouseDown={(e) => e.stopPropagation()}>
        <div className="cdlg-head">
          {state.danger ? <Trash2 size={15} className="cdlg-head__icon cdlg-head__icon--danger" /> : <Info size={15} className="cdlg-head__icon cdlg-head__icon--info" />}
          <span className="cdlg-head__title">{state.title}</span>
        </div>
        <p className="cdlg-desc">{state.desc}</p>
        <div className="cdlg-foot">
          <button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>取消</button>
          <button className={`cdlg-btn ${state.danger ? 'cdlg-btn--danger' : 'cdlg-btn--ok'}`} onClick={() => state.onOk()}>
            {state.okText}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  )
}

function InputActionDialog({ state, onClose }: { state: InputState; onClose: () => void }) {
  const [value, setValue] = useState(state.value)
  const [error, setError] = useState('')
  const submit = () => {
    const msg = state.validate?.(value) ?? null
    if (msg) { setError(msg); return }
    state.onOk(value)
  }
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box" onMouseDown={(e) => e.stopPropagation()}>
        <div className="cdlg-head">
          <Edit3 size={15} className="cdlg-head__icon cdlg-head__icon--info" />
          <span className="cdlg-head__title">{state.title}</span>
        </div>
        {state.desc && <p className="cdlg-desc">{state.desc}</p>}
        <input
          autoFocus
          className="fm-dialog-input"
          value={value}
          placeholder={state.placeholder}
          onChange={(e) => { setValue(e.target.value); if (error) setError('') }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') submit()
            if (e.key === 'Escape') onClose()
          }}
        />
        {error && <div className="fm-dialog-error">{error}</div>}
        <div className="cdlg-foot" style={{ marginTop: 16 }}>
          <button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>取消</button>
          <button className="cdlg-btn cdlg-btn--ok" onClick={submit}>{state.okText ?? '确定'}</button>
        </div>
      </div>
    </div>,
    document.body,
  )
}

function FileInfoDialog({ side, entry, onClose }: { side: Side; entry: FileEntry | null; onClose: () => void }) {
  if (!entry) return null
  const rows = [
    ['位置', side === 'local' ? '本地' : '远程'],
    ['类型', entryKind(entry)],
    ['名称', entry.name],
    ['路径', entry.path],
    ['大小', entry.isDir ? '-' : formatSize(entry.size)],
    ['修改时间', entry.modified || '-'],
    ['权限', entry.permissions || '-'],
  ]
  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div className="cdlg-box fm-info-dialog" onMouseDown={(e) => e.stopPropagation()}>
        <div className="cdlg-head">
          <Info size={15} className="cdlg-head__icon cdlg-head__icon--info" />
          <span className="cdlg-head__title">文件信息</span>
        </div>
        <div className="fm-info-grid">
          {rows.map(([label, value]) => (
            <div key={label} className="fm-info-row">
              <span>{label}</span>
              <strong title={value}>{value}</strong>
            </div>
          ))}
        </div>
        <div className="cdlg-foot" style={{ marginTop: 16 }}>
          <button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>关闭</button>
          <button className="cdlg-btn cdlg-btn--ok" onClick={() => navigator.clipboard.writeText(entry.path).catch(() => {})}>复制路径</button>
        </div>
      </div>
    </div>,
    document.body,
  )
}

function FilePane({ side, title, Icon, path, entries, loading, dragOver, onDrop, onRefresh, onUp, onPath, onPickDir, onOpen, onDragState, onContextMenu, onFilePointerDown, onOpenPicker, selection, actions }: {
  side: Side
  title: string
  Icon: LucideIcon
  path: string
  entries: FileEntry[]
  loading: boolean
  dragOver: boolean
  onDrop: (side: Side, e: React.DragEvent) => void
  onRefresh: () => void
  onUp: () => void
  onPath: (path: string) => void
  onPickDir?: () => void
  onOpen: (entry: FileEntry) => void
  onDragState: (side: Side | null) => void
  onContextMenu: (e: React.MouseEvent, side: Side, entry: FileEntry | null) => void
  onFilePointerDown: (side: Side, entry: FileEntry, e: React.PointerEvent) => void
  onOpenPicker: (anchor: { left: number; top: number; width: number }) => void
  selection: ReturnType<typeof useFileSelection<FileEntry>>
  actions: React.ReactNode
}) {
  const [pathDraft, setPathDraft] = useState(path)
  useEffect(() => setPathDraft(path), [path])

  return (
    <section
      className={`fm-pane${dragOver ? ' fm-pane--drag' : ''}`}
      data-fm-side={side}
      tabIndex={0}
      onKeyDown={selection.keyDown}
      onDragEnter={(e) => { e.preventDefault(); onDragState(side) }}
      onDragOver={(e) => { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; onDragState(side) }}
      onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) onDragState(null) }}
      onDrop={(e) => onDrop(side, e)}
      onContextMenu={(e) => {
        if ((e.target as HTMLElement).closest('.file-row')) return
        onContextMenu(e, side, null)
      }}
    >
      <div className="fm-pane__header">
        <div className="fm-pane__title"><Icon size={14} />{title}</div>
        {actions}
        <div className="fm-pane__actions">
          {onPickDir && <button className="ssh-panel__btn" onClick={onPickDir} data-tip="选择本地目录"><FolderOpen size={13} /></button>}
          <button className="ssh-panel__btn" onClick={onRefresh} data-tip="刷新"><RefreshCw size={13} /></button>
        </div>
      </div>
      <div className="fm-pathbar">
        <button className="file-nav-btn" onClick={onUp} data-tip="上级目录"><ArrowLeft size={12} /></button>
        <input
          className="file-path-input"
          value={pathDraft}
          onChange={e => setPathDraft(e.target.value)}
          onKeyDown={e => {
            if (e.key === 'Enter') onPath(pathDraft.trim() || (side === 'remote' ? '/' : path))
            if (e.key === 'Escape') setPathDraft(path)
          }}
          onBlur={() => setPathDraft(path)}
        />
        <button className="file-nav-btn fm-path-menu-btn" onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          onOpenPicker({ left: r.left, top: r.bottom + 8, width: r.width })
        }} data-tip="选择目录">
          <ChevronDown size={12} strokeWidth={2} />
        </button>
      </div>
      <div className="ssh-panel__body fm-pane__body">
        {dragOver && <div className="file-drop-overlay"><Upload size={20} /><span>{side === 'remote' ? '松开上传到远程目录' : '松开下载到本地目录'}</span><small>{path}</small></div>}
        {loading ? (
          <div className="panel-loading"><Loader2 size={20} className="spin" /></div>
        ) : (
          <FileList layout={side}>
            {entries.length === 0 && <div className="fm-empty">目录为空</div>}
            {entries.map(entry => (
              <div
                key={entry.path}
                data-folder={entry.isDir ? entry.path : undefined}
                className={`file-row${selection.paths.has(entry.path) ? ' file-row--selected' : ''}`}
                onPointerDown={(e) => {
                  e.currentTarget.closest('section')?.focus({ preventScroll: true })
                  if (e.button === 2 && !selection.paths.has(entry.path)) selection.select(entry, e)
                  onFilePointerDown(side, entry, e)
                }}
                onClick={e => selection.select(entry, e)}
                onDoubleClick={() => onOpen(entry)}
                onContextMenu={(e) => onContextMenu(e, side, entry)}
              >
                <span className="file-row__icon">
                  {entry.isDir ? <Folder size={14} /> : <File size={14} />}
                </span>
                <span className="file-row__name" title={entry.name}>{entry.name}</span>
                <span className="file-row__size">{entry.isDir ? '-' : formatSize(entry.size)}</span>
                <span className="file-row__date">{entry.modified?.slice(5) || '-'}</span>
              </div>
            ))}
          </FileList>
        )}
      </div>
    </section>
  )
}

function LocationPickerDropdown({ side, currentPath, remoteStartPath, connId, anchor, onClose, onConfirm }: {
  side: Side
  currentPath: string
  remoteStartPath: string
  connId: string
  anchor: { left: number; top: number; width: number }
  onClose: () => void
  onConfirm: (path: string) => void | Promise<void>
}) {
  const [path, setPath] = useState(currentPath || (side === 'remote' ? '/' : '/'))
  const [input, setInput] = useState(path)
  const [expanded, setExpanded] = useState<Record<string, boolean>>({})
  const [nodes, setNodes] = useState<Record<string, { loading: boolean; entries: FileEntry[] }>>({})
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)

  const loadChildren = useCallback(async (nextPath: string) => {
    if (nodes[nextPath]?.loading) return
    if (nodes[nextPath]?.entries) return
    setNodes(prev => ({ ...prev, [nextPath]: { loading: true, entries: prev[nextPath]?.entries ?? [] } }))
    try {
      const list = side === 'local'
        ? await invoke<FileEntry[]>('list_local_files', { path: nextPath })
        : await invoke<FileEntry[]>('list_files', { id: connId, path: nextPath })
      setNodes(prev => ({ ...prev, [nextPath]: { loading: false, entries: list.filter(e => e.isDir) } }))
    } catch (e) {
      setNodes(prev => ({ ...prev, [nextPath]: { loading: false, entries: [] } }))
      setError(String(e))
    }
  }, [connId, nodes, side])

  const load = useCallback(async (nextPath: string) => {
    setLoading(true)
    setError('')
    try {
      const list = side === 'local'
        ? await invoke<FileEntry[]>('list_local_files', { path: nextPath })
        : await invoke<FileEntry[]>('list_files', { id: connId, path: nextPath })
      setPath(nextPath)
      setInput(nextPath)
      setExpanded({ [nextPath]: true })
      setNodes({ [nextPath]: { loading: false, entries: list.filter(e => e.isDir) } })
    } catch (e) {
      setError(String(e))
      setNodes({})
    } finally {
      setLoading(false)
    }
  }, [connId, side])

  useEffect(() => {
    load(path)
    setTimeout(() => inputRef.current?.focus(), 40)
  }, [])

  const goUp = () => load(side === 'local' ? localParent(path) : remoteParent(path))
  const goRoot = () => load(side === 'local' ? localRoot(path) : '/')
  const goDefault = () => {
    if (side === 'local') {
      const home = localHome(path)
      if (home) load(home)
    } else {
      load(remoteStartPath || '/')
    }
  }

  const renderNode = (nodePath: string, depth: number): React.ReactNode => {
    const node = nodes[nodePath]
    const childEntries = node?.entries ?? []
    return (
      <div key={nodePath}>
        <button
          className={`fm-tree__row${input === nodePath ? ' fm-tree__row--active' : ''}`}
          style={{ paddingLeft: 10 + depth * 16 }}
          onClick={() => setInput(nodePath)}
          onDoubleClick={() => load(nodePath)}
        >
          <span className="fm-tree__chev" onClick={(e) => {
            e.stopPropagation()
            setExpanded(prev => {
              const next = !prev[nodePath]
              if (next) loadChildren(nodePath)
              return { ...prev, [nodePath]: next }
            })
          }}>
            {node?.loading ? <Loader2 size={12} className="spin" /> : (expanded[nodePath] ? <ChevronRight size={12} style={{ transform: 'rotate(90deg)' }} /> : <ChevronRight size={12} />)}
          </span>
          <Folder size={14} />
          <span className="fm-tree__name">{nodePath === path ? '当前目录' : nodePath.split('/').filter(Boolean).pop() || nodePath}</span>
          <span className="fm-tree__path">{nodePath}</span>
        </button>
        {expanded[nodePath] && childEntries.map(child => renderNode(child.path, depth + 1))}
      </div>
    )
  }

  return createPortal(
    <div
      className="fm-picker-popover"
      style={{ left: Math.max(12, Math.min(anchor.left, window.innerWidth - 560)), top: anchor.top, width: 560 }}
      onMouseDown={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      <div className="fm-picker__header">
        <div className="fm-picker__title">
          {side === 'local' ? <Monitor size={15} /> : <Server size={15} />}
          选择{side === 'local' ? '本地' : '远程'}目录
        </div>
        <button className="ssh-panel__btn" onClick={onClose}><X size={14} /></button>
      </div>
      <div className="fm-picker__path">
        <input
          ref={inputRef}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') load(input.trim() || (side === 'remote' ? '/' : path))
            if (e.key === 'Escape') onClose()
          }}
        />
        <button className="fm-picker__btn" onClick={() => load(input.trim() || path)}>定位</button>
      </div>
      <div className="fm-picker__toolbar">
        <button onClick={goUp}><ArrowLeft size={13} />上级</button>
        <button onClick={goDefault}><Home size={13} />{side === 'local' ? '用户目录' : '默认目录'}</button>
        <button onClick={goRoot}><FolderOpen size={13} />根目录</button>
        <button onClick={() => load(path)}><RefreshCw size={13} />刷新</button>
      </div>
      <div className="fm-picker__body">
        {error && <div className="panel-error" style={{ margin: 8 }}>{error}</div>}
        {loading ? (
          <div className="panel-loading"><Loader2 size={18} className="spin" /></div>
        ) : (
          <div className="fm-tree">
            {renderNode(path, 0)}
          </div>
        )}
      </div>
      <div className="fm-picker__footer">
        <div className="fm-picker__selected">{input}</div>
        <button className="cdlg-btn cdlg-btn--cancel" onClick={onClose}>取消</button>
        <button className="cdlg-btn cdlg-btn--ok" onClick={() => onConfirm(input.trim() || path)}>确定</button>
      </div>
    </div>,
    document.body,
  )
}
