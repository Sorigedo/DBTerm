import { useCallback, useEffect, useRef, useState, type RefObject } from 'react'
import { ArrowDown, ArrowUp, Search, X } from 'lucide-react'
import { useAppStore } from '../../stores/appStore'
import './tool-search.css'
import { highlightTextareas } from './textareaSearchHighlight'

type SearchHit = { element: HTMLElement; start: number; end: number; range?: Range }
type HighlightRegistry = { set: (name: string, value: unknown) => void; delete: (name: string) => void }
let searchSerial = 0
function visible(element: HTMLElement) {
  if (!element.isConnected || !element.getClientRects().length) return false
  for (let node: HTMLElement | null = element; node; node = node.parentElement) {
    const style = getComputedStyle(node)
    if (style.display === 'none' || style.visibility === 'hidden') return false
  }
  return true
}
function textRange(element: HTMLElement, start: number, end: number): Range | undefined {
  const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT)
  let node = walker.nextNode(), offset = 0
  const range = document.createRange()
  let started = false
  while (node) {
    const length = node.textContent?.length ?? 0
    if (!started && start < offset + length) { range.setStart(node, start - offset); started = true }
    if (started && end <= offset + length) { range.setEnd(node, end - offset); return range }
    offset += length; node = walker.nextNode()
  }
}
function scan(root: HTMLElement, query: string): SearchHit[] {
  if (!query) return []
  const escaped = query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const matcher = new RegExp(escaped, 'gi')
  const hits: SearchHit[] = []
  for (const element of root.querySelectorAll<HTMLElement>('textarea, pre')) {
    if (!visible(element) || element.closest('[data-tool-search]')) continue
    const value = element instanceof HTMLTextAreaElement ? element.value : element.textContent ?? ''
    for (const match of value.matchAll(matcher)) {
      const start = match.index!, end = start + match[0].length
      hits.push({ element, start, end, ...(element instanceof HTMLTextAreaElement ? {} : { range: textRange(element, start, end) }) })
    }
  }
  return hits
}

export default function ToolSearch({ rootRef, toolId }: { rootRef: RefObject<HTMLDivElement>; toolId: string }) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [count, setCount] = useState(0)
  const [current, setCurrent] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const hits = useRef<SearchHit[]>([])
  const currentRef = useRef(0)
  const previousSelection = useRef<{ element: HTMLTextAreaElement; start: number; end: number; direction: 'forward' | 'backward' | 'none' }>()
  const highlighted = useRef<HTMLElement>()
  const textareaHighlights = useRef<ReturnType<typeof highlightTextareas>>()
  const mirroredHits = useRef<SearchHit[]>()
  const fallbackRange = useRef<Range>()
  const name = useRef('dbterm-tool-' + ++searchSerial)
  const isCurrent = useCallback(() => {
    const root = rootRef.current
    if (!root || !visible(root)) return false
    if (useAppStore.getState().settingsOpen) return false
    const active = document.activeElement
    const focusedPage = active instanceof HTMLElement ? active.closest('.tool-page') : null
    if (focusedPage) return focusedPage === root
    const state = useAppStore.getState()
    const tab = state.tabs.find(item => item.id === state.activeTabId)
    return tab ? tab.type === 'tool' && tab.toolId === toolId : true
  }, [rootRef, toolId])
  const clearHighlight = useCallback((keepMirror = false) => {
    if (!keepMirror) {
      textareaHighlights.current?.destroy()
      textareaHighlights.current = undefined
      mirroredHits.current = undefined
    }
    const registry = (CSS as typeof CSS & { highlights?: HighlightRegistry }).highlights
    if (!keepMirror) registry?.delete(name.current)
    registry?.delete(name.current + '-active')
    highlighted.current?.classList.remove('tool-search-target')
    highlighted.current = undefined
    const selection = window.getSelection()
    if (fallbackRange.current && selection?.rangeCount && selection.getRangeAt(0) === fallbackRange.current) selection.removeAllRanges()
    fallbackRange.current = undefined
  }, [])
  const mark = useCallback((index: number, locate = true) => {
    clearHighlight(true)
    const registry = (CSS as typeof CSS & { highlights?: HighlightRegistry }).highlights
    const HighlightCtor = (window as unknown as { Highlight?: new (...ranges: Range[]) => { add: (range: Range) => void } }).Highlight
    const hit = hits.current[index]
    const changed = mirroredHits.current !== hits.current
    if (changed) {
      textareaHighlights.current?.destroy()
      textareaHighlights.current = highlightTextareas(hits.current)
      mirroredHits.current = hits.current
    }
    textareaHighlights.current?.update(index)
    if (registry && HighlightCtor) {
      if (changed) {
        const all = new HighlightCtor()
        for (const item of hits.current) if (item.range) all.add(item.range)
        registry.set(name.current, all)
      }
      if (hit?.range) registry.set(name.current + '-active', new HighlightCtor(hit.range))
    }
    if (!hit || !locate) return
    highlighted.current = hit.element
    hit.element.classList.add('tool-search-target')
    if (hit.element instanceof HTMLTextAreaElement) {
      if (document.activeElement === hit.element) return
      const element = hit.element
      if (previousSelection.current?.element !== element) {
        const previous = previousSelection.current
        if (previous?.element.isConnected) previous.element.setSelectionRange(previous.start, previous.end, previous.direction)
        previousSelection.current = { element, start: element.selectionStart, end: element.selectionEnd, direction: element.selectionDirection }
      }
      element.setSelectionRange(hit.start, hit.end)
      const style = getComputedStyle(element)
      const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.5
      const before = element.value.slice(0, hit.start).split('\n')
      const columns = Math.max(1, Math.floor(element.clientWidth / (parseFloat(style.fontSize) * 0.6)))
      const line = before.reduce((sum, value) => sum + (element.wrap === 'off' ? 1 : Math.max(1, Math.ceil(value.length / columns))), 0) - 1
      element.scrollTop = Math.max(0, line * lineHeight - element.clientHeight / 2)
      if (element.wrap === 'off') element.scrollLeft = Math.max(0, before[before.length - 1].length * parseFloat(style.fontSize) * 0.6 - element.clientWidth / 2)
    } else if (hit.range) {
      if (!registry || !HighlightCtor) { const selection = window.getSelection(); selection?.removeAllRanges(); selection?.addRange(hit.range); fallbackRange.current = hit.range }
      const rect = hit.range.getBoundingClientRect()
      for (let parent = hit.element.parentElement; parent && parent !== rootRef.current?.parentElement; parent = parent.parentElement) {
        if (parent.scrollHeight > parent.clientHeight && ['auto', 'scroll'].includes(getComputedStyle(parent).overflowY)) {
          const bounds = parent.getBoundingClientRect()
          if (rect.top < bounds.top || rect.bottom > bounds.bottom) parent.scrollTop += rect.top - bounds.top - parent.clientHeight / 2
        }
      }
    }
    hit.element.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [clearHighlight, rootRef])
  const close = useCallback(() => {
    setOpen(false); clearHighlight()
    rootRef.current?.dispatchEvent(new CustomEvent('tool-search-query', { detail: '' }))
    const previous = previousSelection.current
    if (previous?.element.isConnected) previous.element.setSelectionRange(previous.start, previous.end, previous.direction)
    previousSelection.current = undefined
    hits.current = []; setCount(0); currentRef.current = 0; setCurrent(0)
  }, [clearHighlight, rootRef])
  const show = useCallback(() => { setOpen(true); requestAnimationFrame(() => { input.current?.focus(); input.current?.select() }) }, [])
  const move = useCallback((direction: number) => {
    if (!hits.current.length) return
    const next = (currentRef.current + direction + hits.current.length) % hits.current.length
    currentRef.current = next; setCurrent(next); mark(next)
  }, [mark])
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !isCurrent() || event.altKey || event.isComposing) return
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'f') {
        event.preventDefault(); event.stopPropagation(); show()
      } else if (open && event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); close() }
    }
    document.addEventListener('keydown', onKey, true)
    return () => document.removeEventListener('keydown', onKey, true)
  }, [isCurrent, show, open, close])
  useEffect(() => {
    if (!open) return
    const root = rootRef.current
    if (!root) return
    let frame = 0
    const refresh = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        if (!visible(root)) { clearHighlight(); return }
        hits.current = scan(root, query)
        const index = Math.min(currentRef.current, Math.max(0, hits.current.length - 1))
        currentRef.current = index; setCurrent(index); setCount(hits.current.length); mark(index)
      })
    }
    root.dispatchEvent(new CustomEvent('tool-search-query', { detail: query }))
    currentRef.current = 0
    refresh()
    const observer = new MutationObserver(records => {
      if (records.some(record => {
        const element = record.target instanceof Element ? record.target : record.target.parentElement
        return !element?.closest('[data-tool-search]')
      })) refresh()
    })
    observer.observe(root, { childList: true, subtree: true, characterData: true })
    const edited = (event: Event) => {
      if (event.target === previousSelection.current?.element) previousSelection.current = undefined
      refresh()
    }
    root.addEventListener('input', edited)
    return () => { cancelAnimationFrame(frame); observer.disconnect(); root.removeEventListener('input', edited); clearHighlight() }
  }, [open, query, rootRef, mark, clearHighlight])
  useEffect(() => {
    if (!open) return
    let frame = 0
    const unsubscribe = useAppStore.subscribe(() => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => { if (open && !isCurrent()) close() })
    })
    return () => { cancelAnimationFrame(frame); unsubscribe() }
  }, [open, isCurrent, close])
  useEffect(() => () => {
    clearHighlight()
    const previous = previousSelection.current
    if (previous?.element.isConnected) previous.element.setSelectionRange(previous.start, previous.end, previous.direction)
  }, [clearHighlight])
  return <div className={'tool-search' + (open ? ' is-open' : '')} data-tool-search>
    {!open ? <button type="button" className="tool-search-open" onClick={show} title="搜索工具内容（Ctrl/Cmd+F）" aria-label="搜索工具内容"><Search size={14} /><span>搜索</span></button> : <>
      <Search size={14} className="tool-search-icon" />
      <input ref={input} value={query} onChange={event => setQuery(event.target.value)} placeholder="搜索原文与结果" aria-label="搜索工具内容" spellCheck={false}
        onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); event.stopPropagation(); move(event.shiftKey ? -1 : 1) } }} />
      <span className="tool-search-count" role="status">{count ? current + 1 : 0}/{count}</span>
      <button type="button" disabled={!count} onClick={() => move(-1)} aria-label="上一个匹配" title="上一个（Shift+Enter）"><ArrowUp size={14} /></button>
      <button type="button" disabled={!count} onClick={() => move(1)} aria-label="下一个匹配" title="下一个（Enter）"><ArrowDown size={14} /></button>
      <button type="button" onClick={close} aria-label="关闭搜索" title="关闭（Esc）"><X size={14} /></button>
    </>}
    <style>{'::highlight(' + name.current + '){background-color:var(--warning);color:var(--bg)}::highlight(' + name.current + '-active){background-color:var(--accent);color:var(--bg)}'}</style>
  </div>
}
