import { useEffect } from 'react'
import { createPortal } from 'react-dom'
import { X } from 'lucide-react'
import ToolDirectory from './ToolDirectory'
import './tools-layout.css'

interface Props {
  onClose: () => void
}

export default function ToolsLauncher({ onClose }: Props) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return createPortal(
    <div className="tools-launcher-mask" onMouseDown={onClose}>
      <div className="tools-launcher" role="dialog" aria-modal="true" aria-labelledby="tools-launcher-title" onMouseDown={(e) => e.stopPropagation()}>
        <div className="tools-launcher__head">
          <div>
            <div className="tools-launcher__title" id="tools-launcher-title">工具</div>
            <div className="tools-launcher__sub">按分类选择工具</div>
          </div>
          <button className="tools-launcher__close" onClick={onClose} aria-label="关闭工具" data-tip="关闭">
            <X size={16} />
          </button>
        </div>

        <ToolDirectory gridClassName="tools-launcher__grid" onOpen={onClose} />
      </div>
    </div>,
    document.body
  )
}
