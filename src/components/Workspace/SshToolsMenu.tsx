import { useState, useRef } from 'react'
import { createPortal } from 'react-dom'
import {
  FolderOpen, BookOpen, BarChart2, Scissors, GitBranch,
  Radio, Zap, Wrench, Power, RefreshCw, SquareSplitHorizontal, SquareSplitVertical,
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { useAppStore } from '../../stores/appStore'
import type { SshPanelType } from '../../stores/appStore'
import { useSettingsStore } from '../../stores/settingsStore'
import { DEFAULT_SHORTCUTS, displayShortcutStr } from '../../utils/shortcuts'
import { useShortcuts } from '../../utils/useShortcuts'

const PANELS: { panel: SshPanelType; label: string; Icon: LucideIcon; shortcutId?: string }[] = [
  { panel: 'files',     label: '文件管理', Icon: FolderOpen, shortcutId: 'sshFiles'   },
  { panel: 'history',   label: '命令历史', Icon: BookOpen,   shortcutId: 'sshHistory' },
  { panel: 'perf',      label: '性能面板', Icon: BarChart2,  shortcutId: 'sshPerf'    },
  { panel: 'snippets',  label: '命令片段', Icon: Scissors },
  { panel: 'tunnel',    label: '端口转发', Icon: GitBranch },
]

interface Props {
  isLocalTerm: boolean
  onQuickConn?: () => void
  shortcutsEnabled?: boolean
  disconnected?: boolean
  onDisconnect?: () => void
  onReconnect?: () => void
  splitControls?: {
    activeDirection: 'h' | 'v' | null
    onToggle: (direction: 'h' | 'v') => void
  }
}

export default function SshToolsMenu({ isLocalTerm, onQuickConn, shortcutsEnabled = true, disconnected = false, onDisconnect, onReconnect, splitControls }: Props) {
  const activeSshPanel   = useAppStore(s => s.activeSshPanel)
  const toggleSshPanel   = useAppStore(s => s.toggleSshPanel)
  const broadcastMode    = useAppStore(s => s.broadcastMode)
  const setBroadcastMode = useAppStore(s => s.setBroadcastMode)
  const shortcuts        = useSettingsStore(s => s.shortcuts)
  const [open, setOpen]  = useState(false)
  const btnRef = useRef<HTMLButtonElement>(null)

  const panels = isLocalTerm ? PANELS.filter(p => p.panel === 'history') : PANELS
  const menuPanels = panels
  const hasMenu = menuPanels.length > 0
  const shortcutText = (id?: string) => id ? displayShortcutStr(shortcuts[id] ?? DEFAULT_SHORTCUTS[id] ?? '') : ''

  useShortcuts('global', {
    sshFiles: () => { if (!isLocalTerm) toggleSshPanel('files') },
    sshHistory: () => toggleSshPanel('history'),
    sshPerf: () => { if (!isLocalTerm) toggleSshPanel('perf') },
  }, shortcutsEnabled)

  const pos = () => {
    const r = btnRef.current?.getBoundingClientRect()
    return r ? { top: r.bottom + 4, right: window.innerWidth - r.right } : {}
  }

  return (
    <>
      {hasMenu && (
        <button
          ref={btnRef}
          className={`ssh-action-btn ssh-action-btn--menu${open ? ' active' : ''}`}
          onClick={() => setOpen(v => !v)}
          aria-label={isLocalTerm ? '终端工具' : 'SSH 工具'}
          data-tip={isLocalTerm ? '终端工具' : 'SSH 工具'}
          aria-haspopup="menu"
          aria-expanded={open}
          style={{ border: 'none', cursor: 'pointer' }}
        >
          <Wrench size={14} strokeWidth={1.8} />
        </button>
      )}

      {hasMenu && open && createPortal(
        <>
          <div className="ssh-menu__mask" onClick={() => setOpen(false)} />
          <div className="ssh-menu" style={{ position: 'fixed', zIndex: 1000, ...pos() }}>
            {splitControls && <>
              {([
                { direction: 'h', label: '左右分屏', Icon: SquareSplitHorizontal },
                { direction: 'v', label: '上下分屏', Icon: SquareSplitVertical },
              ] as const).map(({ direction, label, Icon }) => (
                <button key={direction} className={'ssh-menu__item' + (splitControls.activeDirection === direction ? ' active' : '')}
                  onClick={() => { splitControls.onToggle(direction); setOpen(false) }}>
                  <Icon size={13} strokeWidth={1.8} />
                  <span>{splitControls.activeDirection === direction ? '取消' + label : label}</span>
                </button>
              ))}
              <div className="ssh-menu__sep" />
            </>}
            {menuPanels.map(({ panel, label, Icon, shortcutId }) => (
              <button
                key={panel}
                className={`ssh-menu__item${activeSshPanel === panel ? ' active' : ''}`}
                onClick={() => { toggleSshPanel(panel); setOpen(false) }}
                data-shortcut={shortcutText(shortcutId)}
              >
                <Icon size={13} strokeWidth={1.8} />
                <span>{label}</span>
                {shortcutText(shortcutId) && <kbd>{shortcutText(shortcutId)}</kbd>}
              </button>
            ))}
            {!isLocalTerm && (
              <>
                <div className="ssh-menu__sep" />
                <button
                  className={`ssh-menu__item${broadcastMode ? ' active' : ''}`}
                  onClick={() => setBroadcastMode(!broadcastMode)}
                >
                  <Radio size={13} strokeWidth={1.8} />
                  <span>{broadcastMode ? '广播模式（已开）' : '多端广播'}</span>
                </button>
                {onQuickConn && (
                  <button
                    className="ssh-menu__item"
                    onClick={() => { onQuickConn(); setOpen(false) }}
                  >
                    <Zap size={13} strokeWidth={1.8} />
                    <span>快速连接</span>
                  </button>
                )}
              </>
            )}
            {(disconnected ? onReconnect : onDisconnect) && <>
              <div className="ssh-menu__sep" />
              <button className="ssh-menu__item" onClick={() => {
                setOpen(false)
                if (disconnected) onReconnect?.()
                else onDisconnect?.()
              }}>
                {disconnected ? <RefreshCw size={13} /> : <Power size={13} />}
                <span>{disconnected ? '重新连接' : isLocalTerm ? '断开终端' : '断开 SSH 连接'}</span>
              </button>
            </>}
          </div>
        </>,
        document.body,
      )}
    </>
  )
}
