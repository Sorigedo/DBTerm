interface TextareaHit { element: HTMLElement; start: number; end: number }
interface HighlightSet { add: (range: Range) => void }
interface Registry { set: (name: string, highlight: HighlightSet) => void; delete: (name: string) => void }
let serial = 0
/** Keep one text mirror per textarea; navigation changes only the active range. */
export function highlightTextareas(hits: readonly TextareaHit[]) {
  const registry = (CSS as typeof CSS & { highlights?: Registry }).highlights
  const HighlightCtor = (window as unknown as { Highlight?: new (...ranges: Range[]) => HighlightSet }).Highlight
  const name = 'dbterm-textarea-' + ++serial
  const useRanges = Boolean(registry && HighlightCtor)
  const groups = new Map<HTMLTextAreaElement, { start: number; end: number; index: number }[]>()
  hits.forEach((hit, index) => {
    if (!(hit.element instanceof HTMLTextAreaElement)) return
    const group = groups.get(hit.element) ?? []
    group.push({ start: hit.start, end: hit.end, index })
    groups.set(hit.element, group)
  })
  const updates: ((index: number) => void)[] = []
  const fallbackMarks = new Map<number, HTMLElement>()
  const cleanups: (() => void)[] = []
  let previousMark: HTMLElement | undefined
  for (const [element, matches] of groups) {
    const overlay = document.createElement('div')
    overlay.className = 'tool-search-textarea-overlay'
    overlay.setAttribute('aria-hidden', 'true')
    const content = document.createElement('div')
    content.className = 'tool-search-textarea-mirror'
    const style = getComputedStyle(element)
    for (const property of ['font-family', 'font-size', 'font-weight', 'font-style', 'line-height', 'letter-spacing', 'text-align', 'text-indent', 'text-transform', 'tab-size', 'padding-top', 'padding-bottom', 'padding-left', 'padding-right', 'word-break', 'direction']) {
      content.style.setProperty(property, style.getPropertyValue(property))
    }
    content.style.whiteSpace = element.wrap === 'off' ? 'pre' : 'pre-wrap'
    content.style.overflowWrap = element.wrap === 'off' ? 'normal' : 'break-word'
    let positioned = false
    let paint = () => {}
    if (useRanges && registry && HighlightCtor) {
      const text = document.createTextNode(element.value + '\n')
      content.append(text)
      const groupName = name + '-' + updates.length
      let current = -1
      const rangeAt = (index: number) => {
        const match = matches[index]
        const range = document.createRange()
        range.setStart(text, match.start); range.setEnd(text, match.end)
        return range
      }
      paint = () => {
        // 首次 update 早于定位 RAF；此时镜像尚未限宽，会把整段文本当成可见区域。
        if (!positioned) return
        const bounds = overlay.getBoundingClientRect()
        if (!bounds.height) return
        const visible: Range[] = []
        // Text flows in document order. Binary search the first visible match,
        // then paint only viewport ranges; all offsets remain searchable.
        let low = 0, high = matches.length
        while (low < high) {
          const middle = (low + high) >>> 1
          if (rangeAt(middle).getBoundingClientRect().bottom < bounds.top) low = middle + 1
          else high = middle
        }
        for (let i = low; i < matches.length; i++) {
          const range = rangeAt(i)
          const rect = range.getBoundingClientRect()
          if (rect.top > bounds.bottom) break
          if (rect.right >= bounds.left && rect.left <= bounds.right) visible.push(range)
        }
        registry.set(groupName, new HighlightCtor(...visible))
        const active = matches.findIndex(match => match.index === current)
        if (active >= 0) registry.set(groupName + '-active', new HighlightCtor(rangeAt(active)))
        else registry.delete(groupName + '-active')
      }
      const style = document.createElement('style')
      style.textContent = '::highlight(' + groupName + '){background-color:color-mix(in srgb,var(--warning) 48%,transparent);color:transparent}::highlight(' + groupName + '-active){background-color:color-mix(in srgb,var(--warning) 75%,transparent);color:transparent}'
      document.head.append(style)
      updates.push(index => { current = index; paint() })
      cleanups.push(() => { registry.delete(groupName); registry.delete(groupName + '-active'); style.remove() })
    } else {
      // Older webviews retain the same visible highlighting and navigation.
      let offset = 0
      for (const match of matches) {
        content.append(document.createTextNode(element.value.slice(offset, match.start)))
        const mark = document.createElement('mark')
        mark.textContent = element.value.slice(match.start, match.end)
        content.append(mark); fallbackMarks.set(match.index, mark)
        offset = match.end
      }
      content.append(document.createTextNode(element.value.slice(offset) + '\n'))
    }
    overlay.append(content)
    document.body.append(overlay)
    let frame = 0
    const position = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const rect = element.getBoundingClientRect()
        overlay.style.left = rect.left + element.clientLeft + 'px'
        overlay.style.top = rect.top + element.clientTop + 'px'
        overlay.style.width = element.clientWidth + 'px'
        overlay.style.height = element.clientHeight + 'px'
        content.style.width = element.clientWidth + 'px'
        content.style.transform = 'translate(' + -element.scrollLeft + 'px,' + -element.scrollTop + 'px)'
        positioned = true
        paint()
      })
    }
    const observer = new ResizeObserver(position)
    observer.observe(element)
    window.addEventListener('scroll', position, true)
    window.addEventListener('resize', position)
    position()
    cleanups.push(() => { cancelAnimationFrame(frame); observer.disconnect(); window.removeEventListener('scroll', position, true); window.removeEventListener('resize', position); overlay.remove() })
  }
  return {
    update(index: number) {
      if (useRanges) {
        updates.forEach(update => update(index))
      } else {
        previousMark?.classList.remove('is-current')
        previousMark = fallbackMarks.get(index)
        previousMark?.classList.add('is-current')
      }
    },
    destroy() { cleanups.forEach(cleanup => cleanup()); updates.length = 0; fallbackMarks.clear(); groups.clear() },
  }
}
