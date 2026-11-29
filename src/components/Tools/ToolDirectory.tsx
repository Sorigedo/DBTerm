import { useState } from 'react'
import { ArrowLeft, ChevronRight } from 'lucide-react'
import { TOOL_ENTRIES, getToolInfo, type ToolGroup, type ToolInfo } from './catalog'
import { openToolTab } from './openToolTab'

interface Props {
  gridClassName: string
  onOpen?: () => void
}

export default function ToolDirectory({ gridClassName, onOpen }: Props) {
  const [group, setGroup] = useState<ToolGroup | null>(null)

  const open = (tool: ToolInfo) => {
    openToolTab(tool.id, tool.title)
    onOpen?.()
  }
  const reset = () => setGroup(null)
  const renderTool = ({ id, title, desc, Icon }: ToolInfo) => (
    <button key={id} className="tool-card" onClick={() => open(getToolInfo(id))} title={desc}>
      <span className="tool-card__icon"><Icon size={21} strokeWidth={1.8} /></span>
      <span className="tool-card__body">
        <span className="tool-card__title">{title}</span>
        <span className="tool-card__desc">{desc}</span>
      </span>
    </button>
  )

  return (
    <div className="tool-directory">
      {group && (
        <div className="tool-directory__breadcrumb">
          <button onClick={reset}><ArrowLeft size={14} />返回全部</button>
          <span role="status">{group?.title}</span>
        </div>
      )}
      <div className={gridClassName} aria-label={group ? group.title : '全部工具'}>
        {group ? group.toolIds.map(id => renderTool(getToolInfo(id))) : TOOL_ENTRIES.map(entry => {
          if (entry.kind === 'tool') return renderTool(entry.tool)
          const item = entry.group
          const Icon = item.Icon
          return (
            <button key={item.id} className="tool-card tool-card--group" onClick={() => setGroup(item)} aria-label={item.title + '，' + item.toolIds.length + ' 个工具'} title={item.desc}>
              <span className="tool-card__icon"><Icon size={21} strokeWidth={1.8} /></span>
              <span className="tool-card__body">
                <span className="tool-card__title">{item.title}</span>
                <span className="tool-card__desc">{item.desc}</span>
              </span>
              <ChevronRight className="tool-card__arrow" size={15} aria-hidden="true" />
            </button>
          )
        })}
      </div>
    </div>
  )
}
