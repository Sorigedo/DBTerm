import { useEffect, useId, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Download, X } from 'lucide-react'
import { dismissUpdatePrompt, openAppRelease, useAppUpdateStore } from '../stores/appUpdateStore'
import './app-update-dialog.css'

export default function AppUpdateDialog() {
  const open = useAppUpdateStore(s => s.promptOpen)
  const release = useAppUpdateStore(s => s.release)
  const panel = useRef<HTMLDivElement>(null)
  const later = useRef<HTMLButtonElement>(null)
  const titleId = useId()
  const descId = useId()
  const [opening, setOpening] = useState(false)
  useEffect(() => {
    if (!open) return
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null
    later.current?.focus()
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); dismissUpdatePrompt(); return }
      if (event.key !== 'Tab') return
      const buttons = panel.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')
      if (!buttons?.length) return
      const first = buttons[0], last = buttons[buttons.length - 1]
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus() }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus() }
    }
    document.addEventListener('keydown', onKey, true)
    return () => { document.removeEventListener('keydown', onKey, true); if (previous?.isConnected) previous.focus() }
  }, [open])
  if (!open || !release) return null
  return createPortal(
    <div className="cdlg-overlay app-update-overlay">
      <div ref={panel} className="cdlg-box app-update-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
        <button className="app-update-dialog__close" aria-label="关闭更新提醒" onClick={() => dismissUpdatePrompt()}><X size={18} /></button>
        <div className="app-update-dialog__icon"><Download size={24} /></div>
        <h2 id={titleId}>发现新版本</h2>
        <p id={descId} className="app-update-dialog__intro">DBTerm {release.latestVersion.replace(/^v/, '')} 已发布，欢迎更新体验。</p>
        <div className="app-update-dialog__versions"><span>当前版本 <b>{release.currentVersion}</b></span><span aria-hidden="true">→</span><span>最新版本 <b>{release.latestVersion.replace(/^v/, '')}</b></span></div>
        <p className="app-update-dialog__note">前往发布页下载适合你设备的安装包。稍后提醒将在一天后再次提示，跳过则不再提示此版本。</p>
        <div className="cdlg-foot app-update-dialog__actions">
          <button className="app-update-dialog__skip" onClick={() => dismissUpdatePrompt('skip')}>跳过此版本</button>
          <button ref={later} className="cdlg-btn cdlg-btn--cancel" onClick={() => dismissUpdatePrompt()}>稍后提醒</button>
          <button className="cdlg-btn cdlg-btn--ok" disabled={opening} onClick={async () => { setOpening(true); try { if (await openAppRelease()) dismissUpdatePrompt('opened') } finally { setOpening(false) } }}>{opening ? '正在打开…' : '前往更新'}</button>
        </div>
      </div>
    </div>, document.body,
  )
}
