import './ssh-panels.css'
import { pendingDock, confirmDock } from './fileDock'
import { useEffect, useState } from 'react'
import FileManagerWindow from './FileManagerWindow'
import PerfPanel from './PerfPanel'
import FileManagerPanel from './FileManagerPanel'
import CommandHistoryPanel from './CommandHistoryPanel'
import SnippetsPanel from './SnippetsPanel'
import TunnelPanel from './TunnelPanel'
import { useAppStore } from '../../stores/appStore'

interface Props {
  sessionId: string
  initialPath?: string
  panelWidth?: number
  fileDock?: 'right' | 'bottom'
  fileHeight?: number
  onToggleDock?: () => void
  onRunCommand?: (cmd: string) => void
}

export default function SshSidePanel({ sessionId, initialPath, panelWidth, fileDock, fileHeight, onToggleDock, onRunCommand }: Props) {
  const activeSshPanel = useAppStore(s => s.activeSshPanel)
  const closeSshPanel = useAppStore(s => s.closeSshPanel)

  if (!activeSshPanel) return null

  const props = { sessionId, onClose: closeSshPanel }

  const bottom = activeSshPanel === 'files' && fileDock === 'bottom'
  return (
    <div className="ssh-side-panel" style={bottom
      ? { width: '100%', height: fileHeight, maxHeight: '75%' }
      : panelWidth ? { width: panelWidth, maxWidth: activeSshPanel === 'files' ? '80%' : undefined } : undefined}>
      {activeSshPanel === 'perf'      && <PerfPanel {...props} />}
      {activeSshPanel === 'files'     && <FileBrowser key={sessionId} {...props} initialPath={initialPath} fileDock={fileDock} onToggleDock={onToggleDock} />}
      {activeSshPanel === 'history'   && <CommandHistoryPanel {...props} onRunCommand={onRunCommand} />}
      {activeSshPanel === 'snippets'  && <SnippetsPanel {...props} onRunCommand={onRunCommand} />}
      {activeSshPanel === 'tunnel'    && <TunnelPanel {...props} />}
    </div>
  )
}

function FileBrowser({ sessionId, initialPath, fileDock, onToggleDock, onClose }: Props & { onClose: () => void }) {
  const [returned] = useState(() => pendingDock?.connId === sessionId ? pendingDock : undefined)
  useEffect(() => { if (returned) confirmDock(returned) }, [returned])
  const [compact, setCompact] = useState(!fileDock || !!returned?.single)
  const [path, setPath] = useState<string | undefined>(returned?.remotePath)
  const [sourcePath, setSourcePath] = useState(initialPath)
  if (sourcePath !== initialPath) {
    setSourcePath(initialPath)
    setPath(undefined)
  }
  if (compact) return <FileManagerPanel sessionId={sessionId} initialPath={path ?? initialPath} onClose={onClose}
    onDual={fileDock ? p => { setPath(p); setCompact(false) } : undefined} />
  return <FileManagerWindow connId={sessionId} initialLocalPath={returned?.localPath} initialRemotePath={path ?? initialPath} dock={fileDock}
    onToggleDock={onToggleDock} onClose={onClose} onCompact={p => { setPath(p); setCompact(true) }} />
}
