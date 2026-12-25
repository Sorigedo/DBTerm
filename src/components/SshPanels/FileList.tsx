import { useLayoutEffect, useRef, type ReactNode } from 'react'
import './file-list.css'

type Layout = 'local' | 'remote' | 'single'
const columns = [
  { id: 'size', label: '大小', min: 60 },
  { id: 'date', label: '修改时间', min: 92 },
] as const

function Column({ layout, column }: { layout: Layout; column: typeof columns[number] }) {
  const { id, label, min } = column
  const key = `sftp-width-${layout}-${id}`
  const property = `--fm-${id}`
  const drag = useRef<{ pointer: number; x: number; width: number } | null>(null)

  function resize(handle: HTMLElement, width?: number, save = false) {
    const list = handle.closest<HTMLElement>('.file-list')!
    const value = width === undefined ? '' : Math.max(min, Math.min(Math.round(width), list.clientWidth)) + 'px'
    list.style.setProperty(property, value)
    if (save) {
      try {
        if (value) localStorage.setItem(key, value)
        else localStorage.removeItem(key)
      } catch { /* 存储不可用时仍可调整当前列表 */ }
    }
  }

  return (
    <span className={`file-list-header__${id}`}>
      <button type="button" className="fm-resizer" aria-label={`调整${label}列宽`}
        title="拖动或按左右键调整列宽，双击恢复默认"
        onPointerDown={e => {
          if (e.button !== 0 || !e.isPrimary) return
          e.currentTarget.setPointerCapture(e.pointerId)
          drag.current = { pointer: e.pointerId, x: e.clientX, width: e.currentTarget.parentElement!.offsetWidth }
        }}
        onPointerMove={e => {
          const start = drag.current
          if (start?.pointer === e.pointerId) resize(e.currentTarget, start.width + start.x - e.clientX)
        }}
        onLostPointerCapture={e => {
          if (drag.current?.pointer !== e.pointerId) return
          if (drag.current.x !== e.clientX) resize(e.currentTarget, e.currentTarget.parentElement!.offsetWidth, true)
          drag.current = null
        }}
        onDoubleClick={e => resize(e.currentTarget, undefined, true)}
        onKeyDown={e => {
          if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
          e.preventDefault()
          e.stopPropagation()
          resize(e.currentTarget, e.currentTarget.parentElement!.offsetWidth + (e.key === 'ArrowLeft' ? 8 : -8), true)
        }}
      />
      {label}
    </span>
  )
}

export function FileList({ layout, children }: { layout: Layout; children: ReactNode }) {
  const list = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    for (const { id } of columns) {
      try {
        const value = localStorage.getItem(`sftp-width-${layout}-${id}`)
        if (value && /^\d+px$/.test(value)) list.current?.style.setProperty(`--fm-${id}`, value)
      } catch { /* 使用默认列宽 */ }
    }
  }, [layout])
  return (
    <div className="file-list" ref={list}>
      <div className="file-list-header">
        <span className="file-list-header__icon" />
        <span className="file-list-header__name">名称</span>
        {columns.map(column => <Column key={column.id} layout={layout} column={column} />)}
      </div>
      {children}
    </div>
  )
}
