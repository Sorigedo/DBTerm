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
  onRunCommand?: (cmd: string) => void
}

export default function SshSidePanel({ sessionId, initialPath, panelWidth, onRunCommand }: Props) {
  const activeSshPanel = useAppStore(s => s.activeSshPanel)
  const closeSshPanel = useAppStore(s => s.closeSshPanel)

  if (!activeSshPanel) return null

  const props = { sessionId, onClose: closeSshPanel }

  return (
    <div className="ssh-side-panel" style={panelWidth ? { width: panelWidth } : undefined}>
      {activeSshPanel === 'perf'      && <PerfPanel {...props} />}
      {activeSshPanel === 'files'     && <FileManagerPanel {...props} initialPath={initialPath} />}
      {activeSshPanel === 'history'   && <CommandHistoryPanel {...props} onRunCommand={onRunCommand} />}
      {activeSshPanel === 'snippets'  && <SnippetsPanel {...props} onRunCommand={onRunCommand} />}
      {activeSshPanel === 'tunnel'    && <TunnelPanel {...props} />}
    </div>
  )
}
