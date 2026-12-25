import { useEffect, useId, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Download, X, CheckCircle2, ListChecks } from 'lucide-react'
import { dismissUpdatePrompt, downloadAppUpdate, installAppUpdate, openAppRelease, useAppUpdateStore } from '../stores/appUpdateStore'
import { useAppStore } from '../stores/appStore'
import { useConfirmStore } from '../stores/confirmStore'
import './app-update-dialog.css'

export default function AppUpdateDialog() {
  const open = useAppUpdateStore(s => s.promptOpen)
  const release = useAppUpdateStore(s => s.release)
  const download = useAppUpdateStore(s => s.download)
  const panel = useRef<HTMLDivElement>(null)
  const later = useRef<HTMLButtonElement>(null)
  const titleId = useId()
  const descId = useId()
  const [opening, setOpening] = useState(false)
  const downloading = download?.status === 'downloading'
  const ready = download?.status === 'ready' || download?.status === 'installing'
  const installing = download?.status === 'installing'
  const percent = download?.total ? Math.min(100, Math.round(download.downloaded / download.total * 100)) : null
  const formatBytes = (bytes: number) => (bytes / 1024 / 1024).toFixed(1) + ' MB'
  const builtInNotes = release?.latestVersion.replace(/^v/, '') === '0.2.8' ? [
    '优化 SQL 编辑器和 SSH 终端的选中、高亮性能，减少连续操作卡顿。',
    '修复 SSH 搜索高亮随终端滚动后错位的问题。',
    '统一数据库迁移能力判断，不支持的数据库不再展示迁移入口。',
    '完善数据库导出、迁移、表结构编辑和对象复制粘贴体验。',
    '补充数据库变更后的列表、详情和库树自动刷新。',
  ] : []
  const releaseNotes = release?.releaseNotes?.length ? release.releaseNotes : builtInNotes
  const background = useRef(false)
  const manualOnly = release?.downloadAvailable === false
  const note = downloading ? '选择后台下载后，完成时会先询问是否安装。'
    : ready ? '安装时将关闭当前应用，请先保存正在编辑的内容。'
    : manualOnly ? '当前平台暂无可自动安装的更新，请手动下载安装包。'
    : '点击立即更新后，应用将下载安装包，校验通过后退出并安装。'
  const dismiss = () => {
    if (installing || opening) return
    background.current = true
    dismissUpdatePrompt()
  }
  const updateNow = async () => {
    if (downloading || installing || opening) return
    background.current = false
    if (!ready) {
      await downloadAppUpdate()
      const state = useAppUpdateStore.getState()
      if (background.current || !state.promptOpen || state.download?.status !== 'ready' || state.download.version !== release?.latestVersion) return
    }
    await install()
  }
  const install = async () => {
    if (opening || installing) return
    setOpening(true)
    try {
      const unsaved = useAppStore.getState().unsavedTabs()
      if (unsaved.length && !(await useConfirmStore.getState().ask({
        tone: 'danger', title: '退出并安装更新',
        message: `有 ${unsaved.length} 项未保存的内容，退出将丢失这些更改。确定退出并安装更新吗？`,
        detail: unsaved.map(tab => `• ${tab.title}`).join('\n'), confirmText: '仍要退出并安装',
      }))) return
      await installAppUpdate()
    } finally { setOpening(false) }
  }
  useEffect(() => {
    if (!open) return
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
    later.current?.focus()
    const onKey = (event: KeyboardEvent) => {
      if (useConfirmStore.getState().pending) return
      if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); if (!installing && !opening) { background.current = true; dismissUpdatePrompt() } return }
      if (event.key !== 'Tab') return
      const buttons = panel.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')
      if (!buttons?.length) return
      const first = buttons[0], last = buttons[buttons.length - 1]
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus() }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus() }
    }
    document.addEventListener('keydown', onKey, true)
    return () => { document.removeEventListener('keydown', onKey, true); if (previous?.isConnected) previous.focus() }
  }, [open, installing, opening])
  if (!open || !release) return null
  return createPortal(
    <div className="cdlg-overlay app-update-overlay">
      <div ref={panel} className="cdlg-box app-update-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
        <button className="app-update-dialog__close" disabled={installing || opening} aria-label="关闭更新提醒" onClick={dismiss}><X size={18} /></button>
        <div className="app-update-dialog__header">
          <div className="app-update-dialog__icon">{ready ? <CheckCircle2 size={24} /> : <Download size={24} />}</div>
          <div className="app-update-dialog__heading">
            <h2 id={titleId}>{installing ? '正在准备安装' : ready ? '更新已准备就绪' : downloading ? '正在下载更新' : '发现新版本'}</h2>
            <p id={descId} className="app-update-dialog__intro">{installing ? '正在校验安装包，请稍候。' : ready ? '安装包已下载完成，退出当前应用后即可安装。' : downloading ? '下载并校验完成后将自动退出并安装更新。' : `DBTerm ${release.latestVersion.replace(/^v/, '')} 已发布，欢迎更新体验。`}</p>
          </div>
        </div>
        <div className="app-update-dialog__versions"><span>当前版本 <b>{release.currentVersion}</b></span><span aria-hidden="true">→</span><span>最新版本 <b>{release.latestVersion.replace(/^v/, '')}</b></span></div>
        {releaseNotes.length > 0 && <section className="app-update-dialog__changes" aria-labelledby={`${titleId}-changes`}>
          <div className="app-update-dialog__changes-title" id={`${titleId}-changes`}><ListChecks size={15} /> 本次更新</div>
          <ul>{releaseNotes.map((note, index) => <li key={`${index}-${note}`}>{note}</li>)}</ul>
        </section>}
        {downloading && <div className="app-update-dialog__download" aria-live="polite">
          <progress aria-label="更新下载进度" max={100} value={percent ?? undefined} />
          <div><span>{formatBytes(download.downloaded)}{download.total ? ` / ${formatBytes(download.total)}` : ''}</span><span>{percent === null ? '正在下载…' : `${percent}%`}</span></div>
        </div>}
        <p className="app-update-dialog__note">{note}</p>
        {download?.error && <p className="app-update-dialog__error" role="alert">{download.error}</p>}
        <div className="cdlg-foot app-update-dialog__actions">
          {!downloading && !ready && <button className="app-update-dialog__skip" onClick={() => dismissUpdatePrompt('skip')}>跳过此版本</button>}
          {ready && !installing && download?.error && <button className="app-update-dialog__skip" disabled={opening} onClick={() => { void downloadAppUpdate() }}>重新下载</button>}
          <button ref={later} className="cdlg-btn cdlg-btn--cancel" disabled={installing || opening} onClick={dismiss}>{downloading ? '继续后台下载' : ready ? '稍后安装' : '稍后提醒'}</button>
          {!downloading && (!ready && manualOnly
            ? <button className="cdlg-btn cdlg-btn--ok" disabled={opening} onClick={async () => { setOpening(true); try { if (await openAppRelease()) dismissUpdatePrompt('opened') } finally { setOpening(false) } }}>手动下载</button>
            : <button className="cdlg-btn cdlg-btn--ok" disabled={opening || installing} onClick={() => { void updateNow() }}>
                {installing ? '正在启动安装…' : ready ? '退出并安装' : download?.status === 'error' ? '重试更新' : '立即更新'}
              </button>)}
        </div>
      </div>
    </div>, document.body,
  )
}
