import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { HTMLAttributes, ReactNode, RefObject } from 'react'
import './sql-message-log.css'

interface Props extends HTMLAttributes<HTMLDivElement> {
  panelRef: RefObject<HTMLDivElement>
  count: number
  empty: ReactNode
  renderMessage: (index: number) => ReactNode
}

const ESTIMATED_HEIGHT = 64
const OVERSCAN = 8

/** Measure only mounted messages; SQL/error text keeps its full natural height. */
export default function VariableMessageLog({ panelRef, count, empty, renderMessage, ...props }: Props) {
  const heights = useRef(new Map<number, number>())
  const width = useRef(0)
  const followBottom = useRef(false)
  const [revision, setRevision] = useState(0)
  const [viewport, setViewport] = useState({ top: 0, height: 480 })
  const offsets = useMemo(() => {
    const result = new Float64Array(count + 1)
    for (let index = 0; index < count; index++) result[index + 1] = result[index] + (heights.current.get(index) ?? ESTIMATED_HEIGHT)
    return result
  }, [count, revision])
  const indexAt = (position: number) => {
    let low = 0, high = count
    while (low < high) {
      const middle = (low + high) >>> 1
      if (offsets[middle + 1] <= position) low = middle + 1
      else high = middle
    }
    return Math.min(low, Math.max(0, count - 1))
  }
  const start = Math.max(0, indexAt(viewport.top) - OVERSCAN)
  const end = Math.min(count, indexAt(viewport.top + viewport.height) + OVERSCAN + 1)

  useLayoutEffect(() => {
    const panel = panelRef.current
    if (!panel || !followBottom.current) return
    panel.scrollTop = panel.scrollHeight
    setViewport(previous => previous.top === panel.scrollTop && previous.height === panel.clientHeight
      ? previous : { top: panel.scrollTop, height: panel.clientHeight })
  }, [offsets, panelRef])

  useLayoutEffect(() => {
    const panel = panelRef.current
    if (!panel) return
    const measure = () => {
      let changed = false
      if (width.current !== panel.clientWidth) {
        width.current = panel.clientWidth
        heights.current.clear()
        changed = true
      }
      for (const row of panel.querySelectorAll<HTMLElement>('[data-message-index]')) {
        const index = Number(row.dataset.messageIndex)
        const height = row.getBoundingClientRect().height
        if (height > 0 && heights.current.get(index) !== height) { heights.current.set(index, height); changed = true }
      }
      if (changed) setRevision(value => value + 1)
      setViewport(previous => previous.top === panel.scrollTop && previous.height === panel.clientHeight
        ? previous : { top: panel.scrollTop, height: panel.clientHeight })
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(panel)
    for (const row of panel.querySelectorAll<HTMLElement>('[data-message-index]')) observer.observe(row)
    return () => observer.disconnect()
  }, [panelRef, start, end, count])

  return <div {...props} ref={panelRef} className="sql-msglog sql-msglog--expanded" onScroll={event => {
    followBottom.current = event.currentTarget.scrollHeight - event.currentTarget.scrollTop - event.currentTarget.clientHeight <= 2
    setViewport({ top: event.currentTarget.scrollTop, height: event.currentTarget.clientHeight })
    props.onScroll?.(event)
  }}>
    {count === 0 ? empty : <>
      <div aria-hidden="true" style={{ height: offsets[start] }} />
      {Array.from({ length: end - start }, (_, offset) => {
        const index = start + offset
        return <div key={index} className="sql-msglog__item" data-message-index={index}>{renderMessage(index)}</div>
      })}
      <div aria-hidden="true" style={{ height: Math.max(0, offsets[count] - offsets[end]) }} />
    </>}
  </div>
}
