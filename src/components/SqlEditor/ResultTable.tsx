import { useState, useMemo, useCallback, useEffect, useRef, useDeferredValue } from 'react'
import { createPortal } from 'react-dom'
import { Loader2, ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight, ChevronUp, Filter, X, ArrowUpDown, BarChart2, AlertCircle, Copy, PanelRight, ChevronRight as ChevronRightIcon, Plus, Minus, Check, Clock, CalendarDays, Pencil } from 'lucide-react'
import type { EditCtx } from './index'
import type { ConnType } from '../../types'
import { appendRollback } from '../../stores/rollbackStore'
import BlobViewPanel from './BlobViewPanel'
import ChartPanel from './ChartPanel'
import SearchableSelect from '../DbTools/SearchableSelect'
import { useShortcuts } from '../../utils/useShortcuts'
import { useSettingsStore } from '../../stores/settingsStore'
import type { DbResultDefaultView } from '../../stores/settingsStore'
import { useWheelScroll } from '../../utils/wheelScroll'
import { displayShortcutStr, SHORTCUT_DEFS } from '../../utils/shortcuts'
import { toast } from '../../stores/toastStore'
import { useAppStore } from '../../stores/appStore'
import { requireProdConfirm } from '../../stores/confirmStore'
import { formatDuration } from '../../utils/formatDuration'
import { queueBackgroundExport } from '../../utils/exportTasks'
import { copyText } from '../../utils/clipboard'
import { resolveResultCopyMode } from './resultCopyMode'
import { formatDateQuickValue, resolveDateQuickFillKind, type DateQuickFillKind } from './dateQuickFill'
import { planAtomicSave } from './atomicSavePlan'
import { createSaveLifecycle } from './saveLifecycle'
import { stageCellUpdate } from './stagedCellUpdates'
import { isResultViewSettled, narrowResultCandidates, projectResultView, sourceIndexAt, visibleIndexOf } from './resultRowIdentity'
import { buildRollbackUpdates, requireRollbackScalarType } from './rollbackSql'
import { selectResultSqlStrategy } from './resultSqlStrategy'
import { collectSortedRowIndices, formatIndexedRowsInChunks, formatSelectedRowsTsv } from './resultClipboard'
import { emptyResultRowSelection, isResultRowSelected, iterateResultRowSelection, rangeResultRowSelection, resultRowSelectionSize, singleResultRowSelection, toggleResultRowSelection } from './rowSelection'
import { compareResultCellValues } from './resultSort'
import { boundedRowBatches, boundedTextChunks } from './exportDialogStrategy'
import { formatResultTextChunks } from './resultExport'

interface QueryResult {
  columns: string[]
  rows: (string | null)[][]
  rowsAffected: number
  executionTimeMs: number
  truncated?: boolean
}

type StagedChange =
  | { type: 'insert'; row: (string | null)[]; tempId: string }
  | { type: 'delete'; absRow: number; pkValues: (string | null)[] }
  | { type: 'update'; absRow: number; col: number; oldVal: string | null; newVal: string | null; pkValues: (string | null)[] }

const LIMIT_OPTIONS: Array<{ label: string; value: number | null }> = [
  { label: '前 200 行', value: 200 },
  { label: '前 500 行', value: 500 },
  { label: '前 1000 行', value: 1000 },
  { label: '全部', value: null },
]

const GRID_ROW_HEIGHT = 28
const GRID_OVERSCAN = 12
const GRID_DEFAULT_COL_WIDTH = 180
const TEXT_PREVIEW_ROW_LIMIT = 2000
const ASYNC_COPY_ROW_THRESHOLD = 1000
export const CELL_PREVIEW_THRESHOLD = 160

/** 只有确实会被网格截断的文本才启用单击预览。 */
export function shouldPreviewCell(value: string | null | undefined): value is string {
  return typeof value === 'string' && value.length > CELL_PREVIEW_THRESHOLD
}

function RowLimitSelector({ limit, onChange }: { limit: number | null; onChange: (v: number | null) => void }) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!open) return
    const handler = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', handler)
    return () => document.removeEventListener('mousedown', handler)
  }, [open])

  const current = LIMIT_OPTIONS.find(o => o.value === limit) ?? LIMIT_OPTIONS[0]

  return (
    <div ref={ref} style={{ position: 'relative', display: 'inline-flex' }}>
      <button
        className="row-limit-btn"
        onClick={() => setOpen(v => !v)}
        title="切换查询行数上限（立即重新执行）"
      >
        {current.label}
        <svg width="10" height="10" viewBox="0 0 10 10" style={{ marginLeft: 3 }}>
          <path d="M2 3.5L5 6.5L8 3.5" stroke="currentColor" strokeWidth="1.4" fill="none" strokeLinecap="round"/>
        </svg>
      </button>
      {open && (
        <div className="row-limit-menu">
          {LIMIT_OPTIONS.map(opt => (
            <button
              key={String(opt.value)}
              className={`row-limit-menu__item${opt.value === limit ? ' row-limit-menu__item--active' : ''}`}
              onClick={() => { onChange(opt.value); setOpen(false) }}
            >
              {opt.label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

interface Props {
  result: QueryResult | null
  running: boolean
  error: string
  connectionId?: string
  /** 连接类型，用于按方言生成行编辑/复制 SQL 的标识符引号 */
  connType: ConnType
  /** 非空表示结果可行内编辑（单表查询且主键齐全） */
  editCtx?: EditCtx | null
  onRefresh?: () => void
  /** 工具栏传送目标：传入则把操作栏渲染到该节点（如结果区页签行右侧） */
  toolbarSlot?: HTMLElement | null
  /** 是否处于激活标签：false 时不响应结果表快捷键，避免隐藏标签"冒泡"触发 */
  active?: boolean
  /** 当前 Tab 的查询行数上限（独立于全局设置，每个 Tab 各自维护） */
  queryLimit?: number | null
  onQueryLimitChange?: (v: number | null) => void
}

interface CtxMenu {
  x: number
  y: number
  absRow: number
  col: number
  isStaged: boolean
  tempId?: string
}

interface BlobViewState {
  value: string | null
  column: string
  onSave?: (value: string | null) => void
}

interface DateQuickFillState {
  x: number
  y: number
  column: string
  kind: DateQuickFillKind
  onSave: (value: string | null) => void
  onManualEdit: () => void
}

const VIEW_LABELS: Record<'grid' | 'json' | 'text' | 'form', string> = { grid: '表格', json: 'JSON', text: '文本', form: '表单' }

function csvEscape(v: string | null): string {
  if (v === null) return ''
  if (/[",\n\r]/.test(v)) return `"${v.replace(/"/g, '""')}"`
  return v
}

// 当前焦点、事件或文本选区是否在编辑器 / 输入框。
// CodeMirror 只读视图在 WebKit 中不保证 activeElement 始终是 .cm-content，
// 因此也检查 .cm-editor 祖先和选区锚点，避免结果表抢占 DDL 的全选/复制。
function isInEditorOrInput(target?: EventTarget | null): boolean {
  const isEditingElement = (node: EventTarget | Node | null): boolean => {
    const el = node instanceof HTMLElement ? node : node instanceof Node ? node.parentElement : null
    return !!(el && (
      el.tagName === 'INPUT'
      || el.tagName === 'TEXTAREA'
      || el.isContentEditable
      || el.closest('.cm-editor')
    ))
  }
  if (isEditingElement(target ?? null) || isEditingElement(document.activeElement)) return true
  const selection = window.getSelection()
  return !!(selection?.rangeCount && isEditingElement(selection.anchorNode))
}
// 复制聚焦输入框/文本域内选中文本；输入框聚焦时一律拦截（避免落到结果单元格）
function copyInputSelection(): boolean {
  const ae = document.activeElement
  if (ae instanceof HTMLInputElement || ae instanceof HTMLTextAreaElement) {
    const t = ae.value.substring(ae.selectionStart ?? 0, ae.selectionEnd ?? 0)
    if (t) navigator.clipboard.writeText(t).then(() => toast.success('已复制')).catch(() => {})
    return true
  }
  return false
}
// 复制页面文本选区（contentEditable / pre / 单元格文本等）
function copyWindowSelection(): boolean {
  const t = window.getSelection()?.toString() ?? ''
  if (t) { navigator.clipboard.writeText(t).then(() => toast.success('已复制')).catch(() => {}); return true }
  return false
}
function hasWindowTextSelection(): boolean {
  return Boolean(window.getSelection()?.toString())
}
// 当前是否存在「表格区域外」的真实文本选区（如 DDL/属性面板）。
// 用于让 Cmd+C 把这类选区交还浏览器原生复制，而不是被残留的单元格选区抢走。
function textSelectionOutsideGrid(): boolean {
  const sel = window.getSelection()
  if (!sel || sel.rangeCount === 0 || !sel.toString()) return false
  let node: Node | null = sel.anchorNode
  while (node) {
    if (node instanceof HTMLElement && node.classList.contains('result-table-scroll')) return false
    node = node.parentNode
  }
  return true
}

export default function ResultTable({
  result,
  running,
  error,
  connectionId,
  connType,
  editCtx,
  onRefresh,
  toolbarSlot,
  active = true,
  queryLimit = 200,
  onQueryLimitChange,
}: Props) {
  const resultSql = selectResultSqlStrategy(connType)
  const [, setPage] = useState(0)
  const [exportOnlySelected] = useState(false)

  const userShortcuts = useSettingsStore(s => s.shortcuts)
  const dbResultDefaultView = useSettingsStore(s => s.dbResultDefaultView)
  const dbResultFilterDefaultOpen = useSettingsStore(s => s.dbResultFilterDefaultOpen)
  const sc = (id: string) => {
    const combo = userShortcuts[id] ?? SHORTCUT_DEFS.find(d => d.id === id)?.defaultCombo ?? ''
    return displayShortcutStr(combo)
  }

  // K6 — 行详情（内联「表单」形态，非弹窗）
  const [formIdx, setFormIdx] = useState(0)
  const showForm = useCallback((absRow: number) => { setFormIdx(absRow); setViewMode('form') }, [])
  // R7 — BLOB 查看器
  const [blobView, setBlobView] = useState<BlobViewState | null>(null)
  const [dateQuickFill, setDateQuickFill] = useState<DateQuickFillState | null>(null)
  const cellPreviewTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(() => () => {
    if (cellPreviewTimer.current) clearTimeout(cellPreviewTimer.current)
  }, [])
  const scheduleCellPreview = useCallback((e: React.MouseEvent, value: string | null | undefined, column: string, onSave?: (nextValue: string | null) => void) => {
    if (cellPreviewTimer.current) clearTimeout(cellPreviewTimer.current)
    cellPreviewTimer.current = null
    const actuallyTruncated = typeof value === 'string'
      && e.currentTarget instanceof HTMLElement
      && e.currentTarget.scrollWidth > e.currentTarget.clientWidth + 1
    if (e.detail !== 1 || (!shouldPreviewCell(value) && !actuallyTruncated)) return
    cellPreviewTimer.current = setTimeout(() => {
      setBlobView({ value: value ?? null, column, onSave })
      cellPreviewTimer.current = null
    }, 250)
  }, [])
  const cancelCellPreview = useCallback(() => {
    if (cellPreviewTimer.current) {
      clearTimeout(cellPreviewTimer.current)
      cellPreviewTimer.current = null
    }
  }, [])
  useEffect(() => {
    if (!dateQuickFill) return
    const close = () => setDateQuickFill(null)
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') close()
    }
    window.addEventListener('mousedown', close)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('mousedown', close)
      window.removeEventListener('keydown', onKey)
    }
  }, [dateQuickFill])
  const openDateQuickFill = useCallback((
    e: React.MouseEvent,
    col: number,
    onSave: (value: string | null) => void,
    onManualEdit: () => void,
  ): boolean => {
    if (!editCtx || !result) return false
    const column = result.columns[col] ?? ''
    const kind = resolveDateQuickFillKind(editCtx.columnTypes[column])
    if (!kind) return false
    cancelCellPreview()
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect()
    setDateQuickFill({
      x: Math.min(rect.left, window.innerWidth - 220),
      y: Math.min(rect.bottom + 4, window.innerHeight - 190),
      column,
      kind,
      onSave,
      onManualEdit,
    })
    return true
  }, [cancelCellPreview, editCtx, result])
  const applyDateQuickFill = useCallback((kind: DateQuickFillKind) => {
    if (!dateQuickFill) return
    dateQuickFill.onSave(formatDateQuickValue(new Date(), kind))
    setDateQuickFill(null)
  }, [dateQuickFill])
  // M3 — 图表
  const [chartOpen, setChartOpen] = useState(false)

  // K7 — 客户端过滤 & 列排序
  const [filterText, setFilterText] = useState('')
  const [filterCol, setFilterCol] = useState<number>(-1) // -1 = 全列
  const [sortCol, setSortCol] = useState<number>(-1)
  const [sortAsc, setSortAsc] = useState(true)
  // 大结果集过滤/排序放到低优先级渲染，避免输入框每次按键都同步扫描全部行。
  const deferredFilterText = useDeferredValue(filterText)
  const deferredFilterCol = useDeferredValue(filterCol)
  const deferredSortCol = useDeferredValue(sortCol)
  const deferredSortAsc = useDeferredValue(sortAsc)
  const sourceRows = result?.rows ?? []
  const committedFilterView = useRef<{
    rows: (string | null)[][]
    query: string
    column: number
    sortCol: number
    sortAsc: boolean
    sourceIndices: number[] | null
  } | null>(null)
  const previousFilterView = committedFilterView.current
  const filterCandidates = previousFilterView?.rows === sourceRows
    ? narrowResultCandidates(
      previousFilterView.sourceIndices,
      previousFilterView.query,
      deferredFilterText,
      previousFilterView.column,
      deferredFilterCol,
      previousFilterView.sortCol === deferredSortCol && previousFilterView.sortAsc === deferredSortAsc,
    )
    : undefined
  // Store source indices for edits and selected rows; display order is independent.
  const resultView = useMemo(() => projectResultView(result?.rows ?? [], deferredFilterText.trim() ? row => {
    const q = deferredFilterText.trim().toLowerCase()
    if (!q) return true
    return deferredFilterCol >= 0 ? (row[deferredFilterCol] ?? '').toLowerCase().includes(q)
      : row.some(cell => (cell ?? '').toLowerCase().includes(q))
  } : undefined, deferredSortCol >= 0 ? (a, b) => {
    const cmp = compareResultCellValues(a[deferredSortCol] ?? '', b[deferredSortCol] ?? '')
    return deferredSortAsc ? cmp : -cmp
  } : undefined, filterCandidates), [result, deferredFilterText, deferredFilterCol, deferredSortCol, deferredSortAsc, filterCandidates])
  useEffect(() => {
    if (!deferredFilterText.trim()) {
      committedFilterView.current = null
      return
    }
    committedFilterView.current = {
      rows: sourceRows,
      query: deferredFilterText,
      column: deferredFilterCol,
      sortCol: deferredSortCol,
      sortAsc: deferredSortAsc,
      sourceIndices: resultView.sourceIndices,
    }
  }, [sourceRows, deferredFilterText, deferredFilterCol, deferredSortCol, deferredSortAsc, resultView])
  const filteredRows = resultView.rows
  const filterMatchIndex = useRef(-1)
  useEffect(() => { filterMatchIndex.current = -1 }, [resultView])
  function moveFilterMatch(direction: number) {
    if (!isResultViewSettled(filterText, deferredFilterText, filterCol, deferredFilterCol, sortCol, deferredSortCol, sortAsc, deferredSortAsc)) return
    if (!deferredFilterText.trim() || !filteredRows.length) return
    const current = filterMatchIndex.current
    const index = current < 0 ? (direction > 0 ? 0 : filteredRows.length - 1) : (current + direction + filteredRows.length) % filteredRows.length
    filterMatchIndex.current = index
    const absRow = sourceIndexAt(resultView, index)
    const col = deferredFilterCol >= 0 ? deferredFilterCol : Math.max(0, filteredRows[index].findIndex(value => (value ?? '').toLowerCase().includes(deferredFilterText.trim().toLowerCase())))
    setFocusedCell({ absRow, col }); setSelectedRows(singleResultRowSelection(String(absRow)))
    if (viewMode === 'form') setFormIdx(index)
    if (tableScrollRef.current) { tableScrollRef.current.scrollTop = index * GRID_ROW_HEIGHT; syncGridViewport() }
  }
  const [showFilter, setShowFilter] = useState(dbResultFilterDefaultOpen) // 过滤栏默认值来自偏好设置，Mod+F 可临时切换
  const [viewMode, setViewMode] = useState<DbResultDefaultView | 'form'>(dbResultDefaultView) // 结果展示形态
  const [viewMenuOpen, setViewMenuOpen] = useState(false) // 展示方式上弹菜单
  useEffect(() => {
    if (!viewMenuOpen) return
    const close = () => setViewMenuOpen(false)
    window.addEventListener('mousedown', close)
    return () => window.removeEventListener('mousedown', close)
  }, [viewMenuOpen])
  // 列拖拽换位：colOrder 是显示顺序(存真实列索引)，渲染按它排列但 ci 始终是真实索引，
  // 故排序/编辑/过滤等按列索引的逻辑不受影响
  const [colOrder, setColOrder] = useState<number[]>([])
  useEffect(() => { setColOrder(result ? result.columns.map((_, i) => i) : []); setCellSel(null) }, [result])
  // 列宽拖拽：colWidths 存 ci → px 宽度（undefined 表示自动）
  const [colWidths, setColWidths] = useState<Map<number, number>>(new Map())
  useEffect(() => { setColWidths(new Map()) }, [result])
  const colElemRefs = useRef<Map<number, HTMLTableColElement>>(new Map())
  // 滚轮驱动横向滚动条：统一规则（见 utils/wheelScroll）
  const tableScrollRef = useRef<HTMLDivElement>(null)
  useWheelScroll(tableScrollRef)
  const [gridScrollTop, setGridScrollTop] = useState(0)
  const [gridViewportH, setGridViewportH] = useState(360)
  const gridScrollRaf = useRef(0)
  const syncGridViewport = useCallback(() => {
    const el = tableScrollRef.current
    if (!el) return
    setGridViewportH(el.clientHeight || 360)
    setGridScrollTop(el.scrollTop)
  }, [])
  useEffect(() => {
    const el = tableScrollRef.current
    if (!el || viewMode !== 'grid') return
    syncGridViewport()
    const ro = new ResizeObserver(syncGridViewport)
    ro.observe(el)
    return () => ro.disconnect()
  }, [viewMode, syncGridViewport])
  useEffect(() => () => cancelAnimationFrame(gridScrollRaf.current), [])
  const onGridScroll = useCallback(() => {
    cancelAnimationFrame(gridScrollRaf.current)
    gridScrollRaf.current = requestAnimationFrame(syncGridViewport)
  }, [syncGridViewport])
  const startColResize = (e: React.MouseEvent, ci: number, orderIdx: number) => {
    e.stopPropagation()
    e.preventDefault()
    const colEl = colElemRefs.current.get(orderIdx)
    const th = (e.currentTarget as HTMLElement).closest('th') as HTMLElement
    const startX = e.clientX
    const startW = th.getBoundingClientRect().width
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'
    const onMove = (me: MouseEvent) => {
      const newW = Math.max(56, startW + me.clientX - startX)
      if (colEl) { colEl.style.width = `${newW}px`; colEl.style.minWidth = `${newW}px` }
    }
    const onUp = (me: MouseEvent) => {
      const newW = Math.max(56, startW + me.clientX - startX)
      if (colEl) { colEl.style.width = ''; colEl.style.minWidth = '' }
      setColWidths(prev => new Map(prev).set(ci, newW))
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
    }
    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
  }
  const [draggingCol, setDraggingCol] = useState<number | null>(null)
  const [dragOverCol, setDragOverCol]  = useState<number | null>(null)
  const [colDragPreview, setColDragPreview] = useState<{ title: string; x: number; y: number } | null>(null)
  const moveCol = (from: number, to: number) => setColOrder(o => {
    const fp = o.indexOf(from), tp = o.indexOf(to)
    if (fp < 0 || tp < 0 || fp === tp) return o
    const n = [...o]; const [m] = n.splice(fp, 1); n.splice(tp, 0, m); return n
  })
  // WKWebView 不可靠支持 HTML5 DnD API in table-th；改用 mouse 事件 + elementFromPoint
  const startColDrag = (e: React.MouseEvent, ci: number) => {
    if (e.button !== 0) return
    e.preventDefault()
    window.getSelection()?.removeAllRanges()
    const startX = e.clientX
    let active = false
    let over: number | null = null
    let bodyMarked = false
    const onMove = (me: MouseEvent) => {
      if (!active && Math.abs(me.clientX - startX) < 5) return
      if (!active) {
        active = true
        bodyMarked = true
        document.body.classList.add('column-dragging')
        setDraggingCol(ci)
      }
      setColDragPreview({ title: result?.columns[ci] ?? '', x: me.clientX, y: me.clientY })
      const el = document.elementFromPoint(me.clientX, me.clientY)
      const th = el?.closest('[data-colidx]') as HTMLElement | null
      const idx = th ? parseInt(th.dataset.colidx ?? '') : NaN
      const next = !isNaN(idx) ? idx : null
      if (next !== over) { over = next; setDragOverCol(next) }
    }
    const onUp = () => {
      if (active && over != null && over !== ci) moveCol(ci, over)
      setDraggingCol(null); setDragOverCol(null)
      setColDragPreview(null)
      if (bodyMarked) document.body.classList.remove('column-dragging')
      window.getSelection()?.removeAllRanges()
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
    }
    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
  }

  // 多选
  const [selectedRows, setSelectedRows] = useState(emptyResultRowSelection)
  const lastClickedRow = useRef<string | null>(null)

  // 行号栏：点击/拖拽选行 + 右键行菜单（Navicat 风格）
  const rowDragRef = useRef<{ anchorVisible: number } | null>(null)
  const rowDragFocusRef = useRef<number | null>(null)
  const pendingRowDragFocusRef = useRef<number | null>(null)
  const pointerSelectionRaf = useRef<number | null>(null)
  const [rowDragPreview, setRowDragPreview] = useState<{ start: number; end: number } | null>(null)
  const cellDragRef = useRef(false)
  const pendingCellDragFocusRef = useRef<{ r: number; v: number } | null>(null)
  const [rowMenu, setRowMenu] = useState<{ x: number; y: number } | null>(null)
  const [rowMenuSub, setRowMenuSub] = useState<{ x: number; y: number } | null>(null) // 「复制为」子菜单（fixed 定位，避开父菜单 overflow:hidden 裁剪）
  const [textMenu, setTextMenu] = useState<{ x: number; y: number } | null>(null) // JSON/文本/表单 右键复制菜单
  useEffect(() => {
    if (!textMenu) return
    const close = () => setTextMenu(null)
    window.addEventListener('mousedown', close)
    return () => window.removeEventListener('mousedown', close)
  }, [textMenu])
  useEffect(() => {
    if (!rowMenu) return
    const close = () => { setRowMenu(null); setRowMenuSub(null) }
    window.addEventListener('mousedown', close)
    return () => window.removeEventListener('mousedown', close)
  }, [rowMenu])
  const selectRowRange = useCallback((a: number, b: number) => {
    const first = visibleIndexOf(resultView, a)
    const last = visibleIndexOf(resultView, b)
    setSelectedRows(first < 0 || last < 0
      ? emptyResultRowSelection()
      : rangeResultRowSelection(first, last, resultView.sourceIndices))
  }, [resultView])
  const selectVisibleRowRange = useCallback((a: number, b: number) => {
    setSelectedRows(rangeResultRowSelection(a, b, resultView.sourceIndices))
  }, [resultView])
  const blurEditorOrInput = () => {
    const ae = document.activeElement as HTMLElement | null
    if (ae && (ae.classList.contains('cm-content') || ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA')) ae.blur()
  }
  // ── 单元格区域选择（按可视行 r / 可视列 v）──────────────────────────────
  function onCellMouseDown(e: React.MouseEvent, r: number, v: number) {
    if (e.button !== 0) return
    const t = e.target as HTMLElement
    if (t.closest('input, textarea, button')) return
    e.preventDefault() // Shift 扩选也必须阻止浏览器原生文字选区
    if (e.shiftKey && cellSel) {
      rowDragRef.current = null
      rowDragFocusRef.current = null
      setRowDragPreview(null)
      setCellSel({ a: cellSel.a, f: { r, v } })
      setFocusedCell({ absRow: sourceIndexAt(resultView, r), col: colOrderRef.current[v] ?? v })
      if (resultRowSelectionSize(selectedRows)) setSelectedRows(emptyResultRowSelection())
      return
    }
    // SQL 编辑器保留焦点时会导致 Mod+C 被输入框保护逻辑跳过。
    blurEditorOrInput()
    rowDragRef.current = null
    rowDragFocusRef.current = null
    pendingRowDragFocusRef.current = null
    setRowDragPreview(null)
    cellDragRef.current = true
    setCellSel({ a: { r, v }, f: { r, v } })
    setFocusedCell({ absRow: sourceIndexAt(resultView, r), col: colOrderRef.current[v] ?? v })
    if (resultRowSelectionSize(selectedRows)) setSelectedRows(emptyResultRowSelection())   // 选单元格清整行选择（互斥）
  }
  function onCellMouseEnter(r: number, v: number) {
    if (!cellDragRef.current) return
    pendingCellDragFocusRef.current = { r, v }
    schedulePointerSelection()
  }
  function schedulePointerSelection() {
    if (pointerSelectionRaf.current !== null) return
    pointerSelectionRaf.current = requestAnimationFrame(flushPointerSelectionPreview)
  }
  function flushPointerSelectionPreview() {
    if (pointerSelectionRaf.current !== null) {
      cancelAnimationFrame(pointerSelectionRaf.current)
      pointerSelectionRaf.current = null
    }
    const rowFocus = pendingRowDragFocusRef.current
    pendingRowDragFocusRef.current = null
    if (rowFocus !== null && rowDragRef.current) {
      setRowDragPreview({ start: rowDragRef.current.anchorVisible, end: rowFocus })
    }
    const cellFocus = pendingCellDragFocusRef.current
    pendingCellDragFocusRef.current = null
    if (cellFocus) {
      setCellSel(selection => selection ? { a: selection.a, f: cellFocus } : { a: cellFocus, f: cellFocus })
      setFocusedCell({ absRow: sourceIndexAt(resultView, cellFocus.r), col: colOrderRef.current[cellFocus.v] ?? cellFocus.v })
    }
  }
  const pointerSelectionRef = useRef({ preview: flushPointerSelectionPreview, selectRange: selectVisibleRowRange })
  pointerSelectionRef.current = { preview: flushPointerSelectionPreview, selectRange: selectVisibleRowRange }
  useEffect(() => {
    const up = () => {
      pointerSelectionRef.current.preview()
      const drag = rowDragRef.current
      if (drag) {
        pointerSelectionRef.current.selectRange(drag.anchorVisible, rowDragFocusRef.current ?? drag.anchorVisible)
        setRowDragPreview(null)
        rowDragRef.current = null
        rowDragFocusRef.current = null
      }
      cellDragRef.current = false
    }
    window.addEventListener('mouseup', up)
    return () => {
      window.removeEventListener('mouseup', up)
      if (pointerSelectionRaf.current !== null) cancelAnimationFrame(pointerSelectionRaf.current)
      document.body.classList.remove('column-dragging')
      setColDragPreview(null)
    }
  }, [])
  const onRownumMouseDown = useCallback((absRow: number, visibleIndex: number, e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    // preventDefault 会保留原焦点（常为编辑器）→ 让结果区快捷键(复制/Space 等)失效；主动失焦
    blurEditorOrInput()
    window.getSelection()?.removeAllRanges()
    setFocusedCell(null)   // 选行与选单元格互斥
    setCellSel(null)
    cellDragRef.current = false
    pendingCellDragFocusRef.current = null
    if (e.shiftKey && lastClickedRow.current !== null) {
      rowDragRef.current = null
      rowDragFocusRef.current = null
      pendingRowDragFocusRef.current = null
      setRowDragPreview(null)
      const a = parseInt(lastClickedRow.current, 10)
      if (!isNaN(a)) selectRowRange(a, absRow)
    } else if (e.ctrlKey || e.metaKey) {
      rowDragRef.current = null
      rowDragFocusRef.current = null
      pendingRowDragFocusRef.current = null
      setRowDragPreview(null)
      setSelectedRows(prev => toggleResultRowSelection(prev, String(absRow), visibleIndex))
      lastClickedRow.current = String(absRow)
    } else {
      setSelectedRows(singleResultRowSelection(String(absRow)))
      lastClickedRow.current = String(absRow)
      rowDragRef.current = { anchorVisible: visibleIndex }
      rowDragFocusRef.current = visibleIndex
      setRowDragPreview({ start: visibleIndex, end: visibleIndex })
    }
  }, [selectRowRange])
  const onRownumEnter = useCallback((_absRow: number, visibleIndex: number) => {
    if (!rowDragRef.current) return
    rowDragFocusRef.current = visibleIndex
    pendingRowDragFocusRef.current = visibleIndex
    schedulePointerSelection()
  }, [])

  // 行内编辑（双击 → 暂存 update）
  const [editing, setEditing] = useState<{ absRow: number; col: number; val: string; initialVal: string } | null>(null)
  const editInputRef = useRef<HTMLInputElement>(null)
  const filterInputRef = useRef<HTMLInputElement>(null)

  // 暂存变更
  const [stagedChanges, setStagedChanges] = useState<StagedChange[]>([])
  const [committing, setCommitting] = useState(false)
  const [saveNeedsRefresh, setSaveNeedsRefresh] = useState(false)
  const saveLifecycle = useRef(createSaveLifecycle()).current
  const saveContext = useRef({ result, connectionId, schema: editCtx?.schema, table: editCtx?.table })
  saveContext.current = { result, connectionId, schema: editCtx?.schema, table: editCtx?.table }
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])

  // 预览 SQL 模态
  const [previewOpen, setPreviewOpen] = useState(false)

  // 右键菜单
  const [ctxMenu, setCtxMenu] = useState<CtxMenu | null>(null)

  // 键盘操作：当前聚焦的单元格（点击记录）
  const [focusedCell, setFocusedCell] = useState<{ absRow: number; col: number } | null>(null)
  // 单元格矩形区域选择（按可视行/列位置 r/v）：鼠标划过即框选；整行用左侧窄边 gutter
  const [cellSel, setCellSel] = useState<{ a: { r: number; v: number }; f: { r: number; v: number } } | null>(null)
  const cellSelectionBounds = useMemo(() => cellSel ? {
    r0: Math.min(cellSel.a.r, cellSel.f.r),
    r1: Math.max(cellSel.a.r, cellSel.f.r),
    v0: Math.min(cellSel.a.v, cellSel.f.v),
    v1: Math.max(cellSel.a.v, cellSel.f.v),
  } : null, [cellSel])
  // 供原生 copy 事件读取当前可视行/列（避免在其 deps 里引用尚未声明的 pageRows）
  const pageRowsRef = useRef<(string | null)[][]>([])
  const colOrderRef = useRef<number[]>([])
  // 选区 → TSV（按可视行列矩形）
  const cellSelToTsv = (sel: { a: { r: number; v: number }; f: { r: number; v: number } }): string => {
    const r0 = Math.min(sel.a.r, sel.f.r), r1 = Math.max(sel.a.r, sel.f.r)
    const v0 = Math.min(sel.a.v, sel.f.v), v1 = Math.max(sel.a.v, sel.f.v)
    const lines: string[] = []
    for (let r = r0; r <= r1; r++) {
      const row = pageRowsRef.current[r]; if (!row) continue
      const out: string[] = []
      for (let v = v0; v <= v1; v++) out.push(row[colOrderRef.current[v]] ?? '')
      lines.push(out.join('\t'))
    }
    return lines.join('\n')
  }
  async function copyCellSelection(sel: { a: { r: number; v: number }; f: { r: number; v: number } }) {
    const r0 = Math.min(sel.a.r, sel.f.r), r1 = Math.max(sel.a.r, sel.f.r)
    const v0 = Math.min(sel.a.v, sel.f.v), v1 = Math.max(sel.a.v, sel.f.v)
    const rowCount = r1 - r0 + 1
    const columnCount = v1 - v0 + 1
    const text = rowCount > ASYNC_COPY_ROW_THRESHOLD || rowCount * columnCount > 20_000
      ? await formatIndexedRowsInChunks(rowCount, offset => {
          const row = pageRowsRef.current[r0 + offset]
          if (!row) return ''
          const values: string[] = []
          for (let v = v0; v <= v1; v++) values.push(row[colOrderRef.current[v]] ?? '')
          return values.join('\t')
        })
      : cellSelToTsv(sel)
    if (await copyText(text)) toast.success('已复制选中单元格')
  }
  function cellSelectionNeedsAsync(sel: { a: { r: number; v: number }; f: { r: number; v: number } }) {
    const rowCount = Math.abs(sel.a.r - sel.f.r) + 1
    const columnCount = Math.abs(sel.a.v - sel.f.v) + 1
    return rowCount > ASYNC_COPY_ROW_THRESHOLD || rowCount * columnCount > 20_000
  }
  const cellInSel = (r: number, v: number) => {
    const bounds = cellSelectionBounds
    return bounds !== null && r >= bounds.r0 && r <= bounds.r1 && v >= bounds.v0 && v <= bounds.v1
  }

  // 新增行 — 暂存 insert 的行内编辑
  const [insertEditing, setInsertEditing] = useState<{ tempId: string; col: number; val: string; initialVal: string } | null>(null)
  const insertInputRef = useRef<HTMLInputElement>(null)

  // 新查询结果重置
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => {
    setPage(0)
    cancelCellPreview()
    setBlobView(null)
    setEditing(null)
    setInsertEditing(null)
    setStagedChanges([])
    setSelectedRows(emptyResultRowSelection())
    setFilterText('')
    setFilterCol(-1)
    setSortCol(-1)
    setShowFilter(dbResultFilterDefaultOpen)
    setViewMode(dbResultDefaultView)
    setDateQuickFill(null)
    setGridScrollTop(0)
    tableScrollRef.current?.scrollTo({ top: 0 })
    lastClickedRow.current = null
    setRowDragPreview(null)
    rowDragRef.current = null
    rowDragFocusRef.current = null
    pendingRowDragFocusRef.current = null
  }, [result, connectionId, editCtx?.schema, editCtx?.table, dbResultDefaultView, dbResultFilterDefaultOpen])
  useEffect(() => { setSaveNeedsRefresh(false) }, [result, connectionId, editCtx?.schema, editCtx?.table])
  useEffect(() => {
    setCellSel(null)
    setEditing(null)
    setCtxMenu(null)
    setRowMenu(null)
    setFormIdx(0)
    rowDragRef.current = null
    rowDragFocusRef.current = null
    pendingRowDragFocusRef.current = null
    setRowDragPreview(null)
    cellDragRef.current = false
    pendingCellDragFocusRef.current = null
    if (pointerSelectionRaf.current !== null) {
      cancelAnimationFrame(pointerSelectionRaf.current)
      pointerSelectionRaf.current = null
    }
  }, [filterText, filterCol, sortCol, sortAsc])

  // 关闭右键菜单（点击别处）
  useEffect(() => {
    if (!ctxMenu) return
    const close = () => setCtxMenu(null)
    window.addEventListener('mousedown', close)
    return () => window.removeEventListener('mousedown', close)
  }, [ctxMenu])

  // ──────────────────────────────────────────────
  // 辅助：获取某行的 PK 值
  // ──────────────────────────────────────────────
  const getPkValues = useCallback(
    (absRow: number): (string | null)[] => {
      if (!result || !editCtx) return []
      const row = result.rows[absRow]
      if (!row) return []
      return editCtx.pkCols.map((pk) => row[result.columns.indexOf(pk)] ?? null)
    },
    [result, editCtx]
  )

  // ──────────────────────────────────────────────
  // 暂存操作
  // ──────────────────────────────────────────────
  const addInsertRow = useCallback(() => {
    if (!result || saveLifecycle.busy || saveNeedsRefresh) return
    const tempId = `insert-${Date.now()}-${Math.random()}`
    const emptyRow: (string | null)[] = result.columns.map(() => null)
    setStagedChanges((prev) => [...prev, { type: 'insert', row: emptyRow, tempId }])
  }, [result, saveLifecycle, saveNeedsRefresh])

  const deleteSelectedRows = useCallback(() => {
    if (!editCtx || !result || saveLifecycle.busy || saveNeedsRefresh) return
    setStagedChanges((prev) => {
      const next = [...prev]
      for (const key of iterateResultRowSelection(selectedRows)) {
        if (key.startsWith('insert-')) {
          // 删除暂存的 insert
          const idx = next.findIndex((c) => c.type === 'insert' && c.tempId === key)
          if (idx !== -1) next.splice(idx, 1)
        } else {
          const absRow = parseInt(key, 10)
          if (isNaN(absRow)) continue
          // 避免重复
          if (next.some((c) => c.type === 'delete' && c.absRow === absRow)) continue
          const original = next.find(c => c.type === 'update' && c.absRow === absRow)
          const pkValues = original?.type === 'update' ? original.pkValues : getPkValues(absRow)
          for (let i = next.length - 1; i >= 0; i--) {
            const change = next[i]
            if (change.type === 'update' && change.absRow === absRow) next.splice(i, 1)
          }
          next.push({ type: 'delete', absRow, pkValues })
        }
      }
      return next
    })
    setSelectedRows(emptyResultRowSelection())
  }, [editCtx, result, selectedRows, getPkValues, saveLifecycle, saveNeedsRefresh])

  // 双击单元格 → 暂存 update（而非立即提交）
  const startCellEdit = useCallback(
    (absRow: number, col: number, currentVal: string | null) => {
      if (!editCtx || saveLifecycle.busy || saveNeedsRefresh) return
      setEditing({ absRow, col, val: currentVal ?? '', initialVal: currentVal ?? '' })
      setTimeout(() => editInputRef.current?.select(), 30)
    },
    [editCtx, saveLifecycle, saveNeedsRefresh]
  )

  // 统一处理网格与内容预览弹窗提交的单元格更新。
  const saveCellValue = useCallback((absRow: number, col: number, val: string | null) => {
    if (!result || !editCtx || !result.rows[absRow] || saveLifecycle.busy || saveNeedsRefresh) return
    const oldVal = result.rows[absRow][col]
    setStagedChanges(prev => stageCellUpdate(prev, absRow, col, oldVal, val, getPkValues(absRow)))
  }, [result, editCtx, getPkValues, saveLifecycle, saveNeedsRefresh])

  const commitCellEdit = useCallback(() => {
    if (!editing || !result || !editCtx) return
    const { absRow, col, val } = editing
    const row = result.rows[absRow]
    if (!row) { setEditing(null); return }
    if (val === editing.initialVal) { setEditing(null); return }
    // 空字符串与 NULL 是不同数据；设为 NULL 使用独立操作。
    saveCellValue(absRow, col, val)
    setEditing(null)
  }, [editing, result, editCtx, saveCellValue])

  // Insert 行单元格编辑
  const commitInsertEdit = useCallback(() => {
    if (!insertEditing || saveLifecycle.busy || saveNeedsRefresh) return
    const { tempId, col, val } = insertEditing
    if (val === insertEditing.initialVal) { setInsertEditing(null); return }
    setStagedChanges((prev) =>
      prev.map((c) => {
        if (c.type === 'insert' && c.tempId === tempId) {
          const newRow = [...c.row]
          newRow[col] = val
          return { ...c, row: newRow }
        }
        return c
      })
    )
    setInsertEditing(null)
  }, [insertEditing, saveLifecycle, saveNeedsRefresh])

  // ──────────────────────────────────────────────
  // 提交 / 放弃
  // ──────────────────────────────────────────────
  const commitAll = useCallback(async () => {
    if (!editCtx || !connectionId || stagedChanges.length === 0 || saveLifecycle.busy || saveNeedsRefresh) return
    const snapshot = saveContext.current
    const isCurrent = () => mounted.current && saveContext.current.result === snapshot.result
      && saveContext.current.connectionId === snapshot.connectionId
      && saveContext.current.schema === snapshot.schema && saveContext.current.table === snapshot.table
    const conn = useAppStore.getState().connections.find(c => c.id === connectionId)
    let operation: ReturnType<typeof planAtomicSave>
    try { operation = planAtomicSave(stagedChanges) } catch (e) { toast.error(String(e)); return }
    const columns = result?.columns ?? []
    const inserts = stagedChanges.filter((c): c is Extract<StagedChange, { type: 'insert' }> => c.type === 'insert')
    const deletes = stagedChanges.filter((c): c is Extract<StagedChange, { type: 'delete' }> => c.type === 'delete')
    const updates = stagedChanges.filter((c): c is Extract<StagedChange, { type: 'update' }> => c.type === 'update')
    let dispatched = false
    let commitReceiptShown = false
    setCommitting(true)
    const outcome = await saveLifecycle.run({
      confirm: () => requireProdConfirm(conn, `提交 ${stagedChanges.length} 项数据变更到 ${editCtx.schema}.${editCtx.table}`),
      current: isCurrent,
      write: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      if (!isCurrent()) throw new Error('结果集已切换，本次变更未提交')
      dispatched = true
      if (operation === 'insert') {
        await invoke('db_insert_rows', {
          id: connectionId,
          schema: editCtx.schema,
          table: editCtx.table,
          columns,
          rows: inserts.map(ins => ins.row),
        })
      }

      if (operation === 'delete') {
        await invoke('db_delete_rows', {
          id: connectionId,
          schema: editCtx.schema,
          table: editCtx.table,
          pkColumns: editCtx.pkCols,
          pkValuesList: deletes.map(del => del.pkValues),
          baseline: { columns, rows: deletes.map(del => result!.rows[del.absRow]) },
        })
      }

      if (operation === 'update') {
        const grouped = new Map<number, { columns: string[]; values: (string | null)[]; pkColumns: string[]; pkValues: (string | null)[]; expectedValues: (string | null)[] }>()
        for (const upd of updates) {
          const row = grouped.get(upd.absRow) ?? { columns: [], values: [], pkColumns: editCtx.pkCols, pkValues: upd.pkValues, expectedValues: [] }
          row.columns.push(columns[upd.col])
          row.values.push(upd.newVal)
          row.expectedValues.push(upd.oldVal)
          grouped.set(upd.absRow, row)
        }
        if (updates.length === 1) {
          const upd = updates[0]
          await invoke('update_cell', { id: connectionId, schema: editCtx.schema, table: editCtx.table,
            column: columns[upd.col], newValue: upd.newVal, pkColumns: editCtx.pkCols, pkValues: upd.pkValues, expectedValues: [upd.oldVal] })
        } else {
          await invoke('update_cells', { id: connectionId, schema: editCtx.schema, table: editCtx.table, changes: [...grouped.values()] })
        }
      }

      },
      committed: () => {
        setStagedChanges([])
        setSelectedRows(emptyResultRowSelection())
        commitReceiptShown = true
        toast.success('已提交变更，正在刷新结果')
      },
      followUp: async () => {
      let archiveWarning: unknown
      try {
      // R6 回滚 SQL 存档
      if (connectionId && editCtx && result) {
        const tgt = resultSql.tableRef(editCtx.schema, editCtx.table)
        const reverseLines = buildRollbackUpdates(connType, tgt, columns, editCtx.pkCols, editCtx.columnTypes, updates)

        for (const del of deletes) {
          const rowData = result.rows[del.absRow]
          columns.forEach(column => requireRollbackScalarType(column, editCtx.columnTypes))
          reverseLines.push(resultSql.buildInsertSql(tgt, columns, rowData, true))
        }

        if (reverseLines.length > 0) {
          appendRollback({
            ts: Date.now(),
            connId: connectionId,
            schema: editCtx.schema,
            table: editCtx.table,
            sql: reverseLines.join('\n'),
            description: `${updates.length > 0 ? `UPDATE×${updates.length}` : ''}${deletes.length > 0 ? ` DELETE×${deletes.length}` : ''}`.trim(),
          })
        }
      }
      } catch (error) { archiveWarning = error }
      await onRefresh?.()
      if (archiveWarning) throw archiveWarning
      },
    })
    if (outcome.status === 'committed') {
      if (outcome.warning) toast.warning('数据已提交，但刷新或本地记录失败；请刷新核对，勿重复提交：' + String(outcome.warning))
      else if (!commitReceiptShown) toast.success('已提交变更')
    } else if (outcome.status === 'failed') {
      if (dispatched && isCurrent()) setSaveNeedsRefresh(true)
      toast.error((dispatched ? '保存未获成功确认，请先刷新核对数据库后再编辑，勿直接重试：' : '提交失败：') + String(outcome.error))
    } else if (outcome.status === 'stale') {
      toast.info('结果集已切换，本次变更未提交')
    }
    if (mounted.current) setCommitting(false)
  }, [editCtx, connectionId, connType, resultSql, stagedChanges, result, onRefresh, saveLifecycle, saveNeedsRefresh])

  const rollbackAll = useCallback(() => {
    if (saveLifecycle.busy) return
    setStagedChanges([])
    setSelectedRows(emptyResultRowSelection())
  }, [])

  // ──────────────────────────────────────────────
  // 分页 & 行列表
  // ──────────────────────────────────────────────
  // 选中行的数据（按行号升序）
  const selectedRowData = useCallback(() => {
    const idxs = [...iterateResultRowSelection(selectedRows)].map(k => parseInt(k, 10)).filter(n => !isNaN(n)).sort((a, b) => a - b)
    return idxs.map(i => result?.rows[i]).filter((row): row is (string | null)[] => !!row)
  }, [selectedRows, result])

  // 生成选中行文本（多格式），不写剪贴板
  const buildRowsText = useCallback((fmt: 'tsv' | 'csv' | 'json' | 'sql' | 'md'): string => {
    if (!result || resultRowSelectionSize(selectedRows) === 0) return ''
    const rows = selectedRowData()
    if (!rows.length) return ''
    const cols = result.columns
    if (fmt === 'tsv') return formatSelectedRowsTsv(rows)
    if (fmt === 'csv') return [cols.map(csvEscape).join(','), ...rows.map(r => r.map(csvEscape).join(','))].join('\n')
    if (fmt === 'json') return JSON.stringify(rows.map(r => Object.fromEntries(cols.map((c, i) => [c, r[i]]))), null, 2)
    if (fmt === 'sql') {
      const tbl = editCtx ? resultSql.tableRef(editCtx.schema, editCtx.table) : 'your_table'
      return rows.map(row => resultSql.buildInsertSql(tbl, cols, row)).join('\n')
    }
    const h = `| ${cols.join(' | ')} |`
    const d = `| ${cols.map(() => '---').join(' | ')} |`
    return [h, d, ...rows.map(r => `| ${r.map(v => (v ?? 'NULL').replace(/\|/g, '\\|')).join(' | ')} |`)].join('\n')
  }, [selectedRowData, result, editCtx, resultSql])

  const buildRowsTextAsync = useCallback(async (fmt: 'tsv' | 'csv' | 'json' | 'sql' | 'md'): Promise<string> => {
    if (!result || resultRowSelectionSize(selectedRows) === 0) return ''
    const indices = await collectSortedRowIndices(iterateResultRowSelection(selectedRows), result.rows.length)
    if (indices.length === 0) return ''
    const columns = result.columns
    const rowAt = (index: number) => result.rows[indices[index]] ?? []
    if (fmt === 'tsv') {
      return formatIndexedRowsInChunks(indices.length, index => rowAt(index).map(value => value ?? '').join('\t'))
    }
    if (fmt === 'csv') {
      const body = await formatIndexedRowsInChunks(indices.length, index => rowAt(index).map(csvEscape).join(','))
      return `${columns.map(csvEscape).join(',')}\n${body}`
    }
    if (fmt === 'json') {
      const formatObject = (index: number) => JSON.stringify(
        Object.fromEntries(columns.map((column, columnIndex) => [column, rowAt(index)[columnIndex]])),
        null,
        2,
      )
      if (indices.length === 1) return formatObject(0)
      const objects = await formatIndexedRowsInChunks(indices.length, index =>
        formatObject(index).split('\n').map(line => `  ${line}`).join('\n'),
        ',\n',
      )
      return `[\n${objects}\n]`
    }
    if (fmt === 'sql') {
      const tableName = editCtx ? resultSql.tableRef(editCtx.schema, editCtx.table) : 'your_table'
      return formatIndexedRowsInChunks(indices.length, index =>
        resultSql.buildInsertSql(tableName, columns, rowAt(index)),
      )
    }
    const header = `| ${columns.join(' | ')} |\n| ${columns.map(() => '---').join(' | ')} |\n`
    const body = await formatIndexedRowsInChunks(indices.length, index =>
      `| ${rowAt(index).map(value => (value ?? 'NULL').replace(/\|/g, '\\|')).join(' | ')} |`,
    )
    return `${header}${body}`
  }, [selectedRows, result, editCtx, resultSql])

  // 复制选中行（写剪贴板 + 提示）——供右键菜单/导出菜单显式调用
  const copyRows = useCallback(async (fmt: 'tsv' | 'csv' | 'json' | 'sql' | 'md') => {
    const selectedCount = resultRowSelectionSize(selectedRows)
    const text = selectedCount > ASYNC_COPY_ROW_THRESHOLD
      ? await buildRowsTextAsync(fmt)
      : buildRowsText(fmt)
    if (!text) return
    if (await copyText(text)) toast.success(`已复制 ${selectedCount} 行`)
  }, [buildRowsText, buildRowsTextAsync, selectedRows])

  // 复制当前结果集（包含列名）。过滤/排序后按当前可见结果复制，避免用户
  // 误以为工具栏按钮只复制当前虚拟滚动窗口中的几行。
  const copyAllResults = useCallback(async () => {
    if (!result || !filteredRows.length) return
    const tsvCell = (value: string) => /[\t\n\r"]/.test(value)
      ? `"${value.replace(/"/g, '""')}"`
      : value
    const body = await formatIndexedRowsInChunks(filteredRows.length, index =>
      filteredRows[index].map(value => tsvCell(value ?? '')).join('\t'),
    )
    const text = `${result.columns.map(tsvCell).join('\t')}\n${body}`
    if (await copyText(text)) toast.success(`已复制全部 ${filteredRows.length} 行`)
    else toast.error('复制失败，请检查剪贴板权限')
  }, [result, filteredRows])

  // 原生复制事件：Ctrl+C / 右键复制。有文本选区或在编辑器/输入框 → 交给浏览器原生复制（静默）；
  // 仅当"选了行 / 聚焦单元格但无文本选区"时由我们接管，避免"选中即复制 + 到处弹提示"。
  useEffect(() => {
    const onCopy = (e: ClipboardEvent) => {
      const mode = resolveResultCopyMode({
        inputSelection: false,
        editorOrInput: isInEditorOrInput(e.target),
        textSelection: hasWindowTextSelection(),
        selectedRows: resultRowSelectionSize(selectedRows) > 0,
        cellSelection: Boolean(cellSel),
        focusedCell: Boolean(focusedCell),
      })
      if (mode === 'ignore-editor' || mode === 'text-selection') return
      if (mode === 'rows') {
        const selectedCount = resultRowSelectionSize(selectedRows)
        if (selectedCount > ASYNC_COPY_ROW_THRESHOLD) {
          e.preventDefault()
          void copyRows(viewMode === 'json' ? 'json' : 'tsv')
          return
        }
        const t = buildRowsText(viewMode === 'json' ? 'json' : 'tsv')
        if (t) { e.preventDefault(); e.clipboardData?.setData('text/plain', t); toast.success(`已复制 ${selectedCount} 行`) }
      } else if (mode === 'cells' && cellSel) {
        e.preventDefault()
        if (cellSelectionNeedsAsync(cellSel)) void copyCellSelection(cellSel)
        else { e.clipboardData?.setData('text/plain', cellSelToTsv(cellSel)); toast.success('已复制选中单元格') }
      } else if (mode === 'focused-cell' && focusedCell && result) {
        e.preventDefault()
        e.clipboardData?.setData('text/plain', result.rows[focusedCell.absRow]?.[focusedCell.col] ?? '')
        toast.success('已复制单元格')
      }
    }
    document.addEventListener('copy', onCopy)
    return () => document.removeEventListener('copy', onCopy)
  }, [selectedRows, focusedCell, cellSel, result, viewMode, buildRowsText, copyRows])

  // 行号栏右键 → 行菜单
  const onRowCtxMenu = useCallback((e: React.MouseEvent, absRow: number) => {
    e.preventDefault(); e.stopPropagation()
    if (!isResultRowSelected(selectedRows, String(absRow))) {
      setSelectedRows(singleResultRowSelection(String(absRow)))
      lastClickedRow.current = String(absRow)
    }
    setRowMenu({ x: e.clientX, y: e.clientY }); setRowMenuSub(null)
  }, [selectedRows])

  // KB2 结果表快捷键
  useShortcuts('result-table', {
    tableRefresh:  () => { if (!saveLifecycle.busy) onRefresh?.() },
    tableFilter:   () => {
      if (showFilter || filterText) {
        setShowFilter(false); setFilterText(''); setPage(0)
      } else {
        setShowFilter(true); setTimeout(() => filterInputRef.current?.focus(), 0)
      }
    },
    tableAddRow:   () => { if (editCtx) addInsertRow() },
    tableDelRow:   () => { if (editCtx && resultRowSelectionSize(selectedRows) > 0) deleteSelectedRows() },
    tableCommit:   () => { if (stagedChanges.length > 0) commitAll() },
    tableRowDetail: () => {
      if (!filteredRows.length) return
      showForm(Math.max(0, visibleIndexOf(resultView, focusedCell?.absRow ?? -1)))
    },
    tableSetNull: () => {
      if (!focusedCell || !editCtx || !result || saveLifecycle.busy || saveNeedsRefresh) return
      const { absRow, col } = focusedCell
      saveCellValue(absRow, col, null)
    },
    // 注意：Ctrl+C 不再走全局 keydown 拦截，改由原生 copy 事件处理（见上方 useEffect），
    // 以免选中文本时也被接管。Mod+Shift+C 仍保留为"显式复制选中行/单元格"。
    tableCopyRow: () => {
      if (copyInputSelection()) return
      if (isInEditorOrInput()) return
      if (resultRowSelectionSize(selectedRows) > 0) { copyRows(viewMode === 'json' ? 'json' : 'tsv'); return }
      if (cellSel) { void copyCellSelection(cellSel); return }
      if (focusedCell && result) {
        const row = result.rows[focusedCell.absRow] ?? []
        navigator.clipboard.writeText(row.map(v => v ?? '').join('\t')).then(() => toast.success('已复制整行')).catch(() => {})
        return
      }
      if (copyWindowSelection()) return
    },
    tableCopyInsert: () => {
      if (resultRowSelectionSize(selectedRows) > 0) { copyRows('sql'); return }
      if (isInEditorOrInput()) return
      if (!focusedCell || !result) return
      const row = result.rows[focusedCell.absRow] ?? []
      const tbl = editCtx ? resultSql.tableRef(editCtx.schema, editCtx.table) : resultSql.quoteIdentifier('?')
      navigator.clipboard.writeText(resultSql.buildInsertSql(tbl, result.columns, row)).then(() => toast.success('已复制 INSERT 语句')).catch(() => {})
    },
    tableExport: () => { if (result) exportResult('csv') },
    tableViewMode: () => setViewMode(m => m === 'grid' ? 'json' : m === 'json' ? 'text' : m === 'text' ? 'form' : 'grid'),
  }, active)

  const pageRows = filteredRows
  pageRowsRef.current = filteredRows
  colOrderRef.current = colOrder
  const virtualGrid = useMemo(() => {
    const rowCount = filteredRows.length
    if (rowCount === 0) {
      return { rows: [] as Array<{ row: (string | null)[]; absRow: number; visibleIndex: number }>, start: 0, topPad: 0, bottomPad: 0 }
    }
    const visibleCount = Math.ceil(gridViewportH / GRID_ROW_HEIGHT) + GRID_OVERSCAN * 2
    const start = Math.max(0, Math.floor(gridScrollTop / GRID_ROW_HEIGHT) - GRID_OVERSCAN)
    const end = Math.min(rowCount, start + visibleCount)
    return {
      rows: filteredRows.slice(start, end).map((row, i) => ({ row, absRow: sourceIndexAt(resultView, start + i), visibleIndex: start + i })),
      start,
      topPad: start * GRID_ROW_HEIGHT,
      bottomPad: Math.max(0, (rowCount - end) * GRID_ROW_HEIGHT),
    }
	  }, [resultView, gridScrollTop, gridViewportH])
  const rowDragPreviewRange = rowDragPreview
    ? { start: Math.min(rowDragPreview.start, rowDragPreview.end), end: Math.max(rowDragPreview.start, rowDragPreview.end) }
    : null
  const gridTableWidth = 6 + colOrder.reduce((sum, ci) => sum + (colWidths.get(ci) ?? GRID_DEFAULT_COL_WIDTH), 0)

  // Mod+A：全选当前结果区所有单元格（仅激活标签响应；编辑器/输入框内不拦）
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!active || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'a' || e.shiftKey || e.altKey) return
      if (isInEditorOrInput(e.target)) return
      if (pageRows.length === 0 || colOrder.length === 0) return
      e.preventDefault()
      setSelectedRows(emptyResultRowSelection())
      setFocusedCell(null)
      setCellSel({ a: { r: 0, v: 0 }, f: { r: pageRows.length - 1, v: colOrder.length - 1 } })
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [active, pageRows.length, colOrder.length])

  // Mod+C：复制选中单元格/行。
  // WebKit（Tauri WebView）下纯 React 选区不会触发原生 copy 事件，Ctrl/Cmd+C 无任何反应，
  // 这里在 keydown 主动接管；preventDefault 会抑制后续原生 copy 事件，故不会重复复制。
  // 仍优先尊重真实文本选区：无显式选区且存在文本选区时交还浏览器原生复制。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!active || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'c' || e.shiftKey || e.altKey) return
      const mode = resolveResultCopyMode({
        inputSelection: false,
        editorOrInput: isInEditorOrInput(e.target),
        textSelection: textSelectionOutsideGrid() || hasWindowTextSelection(),
        selectedRows: resultRowSelectionSize(selectedRows) > 0,
        cellSelection: Boolean(cellSel),
        focusedCell: Boolean(focusedCell),
      })
      if (mode === 'ignore-editor' || mode === 'text-selection') return
      if (mode === 'rows') {
        e.preventDefault()
        void copyRows(viewMode === 'json' ? 'json' : 'tsv')
        return
      }
      if (mode === 'cells' && cellSel) {
        e.preventDefault(); void copyCellSelection(cellSel)
        return
      }
      if (mode === 'focused-cell' && focusedCell && result) {
        e.preventDefault()
        navigator.clipboard.writeText(result.rows[focusedCell.absRow]?.[focusedCell.col] ?? '').then(() => toast.success('已复制单元格')).catch(() => {})
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [active, selectedRows, focusedCell, cellSel, result, viewMode, copyRows])

  const insertRows = useMemo(
    () => stagedChanges.filter((c) => c.type === 'insert') as Extract<StagedChange, { type: 'insert' }>[],
    [stagedChanges]
  )

  const deletedAbsRows = useMemo(
    () => new Set(stagedChanges.filter((c) => c.type === 'delete').map((c) => (c as Extract<StagedChange, { type: 'delete' }>).absRow)),
    [stagedChanges]
  )

  // absRow → staged update 的 map
  const updateMap = useMemo(() => {
    const m = new Map<string, string | null>()
    for (const c of stagedChanges) {
      if (c.type === 'update') m.set(`${c.absRow}-${c.col}`, c.newVal)
    }
    return m
  }, [stagedChanges])

  // ──────────────────────────────────────────────
  // 导出
  // ──────────────────────────────────────────────
  const exportResult = useCallback(async (format: 'csv' | 'json' | 'sql' | 'md' | 'xlsx') => {
    if (!result || result.rows.length === 0) return
    const selectedCount = resultRowSelectionSize(selectedRows)
    const selectedOnly = exportOnlySelected && selectedCount > 0
    const totalRows = selectedOnly ? selectedCount : result.rows.length
    try {
      const { save } = await import('@tauri-apps/plugin-dialog')
      const path = await save({
        defaultPath: `查询结果.${format}`,
        filters: [{ name: format.toUpperCase(), extensions: [format] }],
      })
      if (!path) return
      queueBackgroundExport({
        connectionId: connectionId ?? 'query-result',
        label: `当前查询结果 · ${format.toUpperCase()}`,
        filePath: path,
        totalRows,
        message: format === 'xlsx' ? '正在生成 Excel 文件…' : '正在生成导出文件…',
        run: async taskId => {
          const selectedIndices = selectedOnly
            ? await collectSortedRowIndices(iterateResultRowSelection(selectedRows), result.rows.length)
            : null
          const exportRows = function* (): Generator<(string | null)[]> {
            if (selectedIndices) {
              for (const index of selectedIndices) yield result.rows[index]
            } else {
              yield* result.rows
            }
          }
          const { invoke } = await import('@tauri-apps/api/core')
          const exportId = `result${taskId.replace(/[^A-Za-z0-9]/g, '')}`
          if (format === 'xlsx') {
            let started = false
            try {
              await invoke('begin_cached_xlsx_export', { exportId, filePath: path, columns: result.columns })
              started = true
              function* xlsxRows(): Generator<string[]> {
                for (const row of exportRows()) yield row.map(value => value ?? '')
              }
              for (const batch of boundedRowBatches(xlsxRows())) {
                await invoke('append_cached_xlsx_export', { exportId, rows: batch })
              }
              const fileBytes = await invoke<number>('finish_cached_xlsx_export', { exportId })
              started = false
              return { fileBytes }
            } catch (error) {
              if (started) await invoke('abort_cached_xlsx_export', { exportId }).catch(() => {})
              throw error
            }
          }

          let started = false
          try {
            await invoke('begin_cached_text_export', { exportId, filePath: path })
            started = true
            const encoder = new TextEncoder()
            let fileBytes = 0
            const parts = formatResultTextChunks(
              result.columns,
              exportRows(),
              format,
              totalRows,
              row => resultSql.buildExportInsertSql('your_table', result.columns, [row]),
            )
            const append = async (content: string) => {
              if (!content) return
              fileBytes += encoder.encode(content).byteLength
              await invoke('append_cached_text_export', { exportId, content })
            }
            for (const chunk of boundedTextChunks(parts)) await append(chunk)
            await invoke('finish_cached_text_export', { exportId })
            started = false
            return { fileBytes }
          } catch (error) {
            if (started) await invoke('abort_cached_text_export', { exportId }).catch(() => {})
            throw error
          }
        },
        complete: info => ({
          progressRows: totalRows,
          fileBytes: info.fileBytes,
          message: `导出完成 · ${totalRows.toLocaleString()} 行`,
        }),
        successMessage: `查询结果导出完成：${totalRows.toLocaleString()} 行`,
      })
    } catch (e) {
      toast.error('创建导出任务失败：' + String(e))
    }
  }, [result, exportOnlySelected, selectedRows, connectionId, resultSql])

  // ──────────────────────────────────────────────
  // 右键菜单处理
  // ──────────────────────────────────────────────
  const handleCellCtxMenu = useCallback(
    (e: React.MouseEvent, absRow: number, col: number, isStaged = false, tempId?: string) => {
      e.preventDefault()
      setCtxMenu({ x: e.clientX, y: e.clientY, absRow, col, isStaged, tempId })
    },
    []
  )

  const handleCtxSetNull = useCallback(() => {
    if (!ctxMenu || !editCtx || !result || saveLifecycle.busy || saveNeedsRefresh) return
    const { absRow, col, isStaged, tempId } = ctxMenu
    if (isStaged && tempId) {
      setStagedChanges((prev) =>
        prev.map((c) => {
          if (c.type === 'insert' && c.tempId === tempId) {
            const newRow = [...c.row]
            newRow[col] = null
            return { ...c, row: newRow }
          }
          return c
        })
      )
    } else {
      const row = result.rows[absRow]
      if (!row) return
      saveCellValue(absRow, col, null)
    }
    setCtxMenu(null)
  }, [ctxMenu, editCtx, result, saveCellValue, saveLifecycle, saveNeedsRefresh])

  const handleCtxCopyCell = useCallback(() => {
    if (!ctxMenu || !result) return
    const { absRow, col, isStaged, tempId } = ctxMenu
    let val: string | null = null
    if (isStaged && tempId) {
      const ins = stagedChanges.find((c) => c.type === 'insert' && c.tempId === tempId)
      if (ins && ins.type === 'insert') val = ins.row[col]
    } else {
      val = result.rows[absRow]?.[col] ?? null
    }
    navigator.clipboard.writeText(val ?? '').then(() => toast.success('已复制单元格')).catch(() => {})
    setCtxMenu(null)
  }, [ctxMenu, result, stagedChanges])

  const handleCtxCopyRow = useCallback(() => {
    if (!ctxMenu || !result) return
    const { absRow, isStaged, tempId } = ctxMenu
    let row: (string | null)[] = []
    if (isStaged && tempId) {
      const ins = stagedChanges.find((c) => c.type === 'insert' && c.tempId === tempId)
      if (ins && ins.type === 'insert') row = ins.row
    } else {
      row = result.rows[absRow] ?? []
    }
    navigator.clipboard.writeText(row.map((v) => v ?? '').join('\t')).then(() => toast.success('已复制整行')).catch(() => {})
    setCtxMenu(null)
  }, [ctxMenu, result, stagedChanges])

  const handleCtxDeleteRow = useCallback(() => {
    if (!ctxMenu || !editCtx || saveLifecycle.busy || saveNeedsRefresh) return
    const { absRow, isStaged, tempId } = ctxMenu
    if (isStaged && tempId) {
      setStagedChanges((prev) => prev.filter((c) => !(c.type === 'insert' && c.tempId === tempId)))
    } else {
      setStagedChanges((prev) => {
        if (prev.some((c) => c.type === 'delete' && c.absRow === absRow)) return prev
        return [...prev, { type: 'delete', absRow, pkValues: getPkValues(absRow) }]
      })
    }
    setCtxMenu(null)
  }, [ctxMenu, editCtx, getPkValues, saveLifecycle, saveNeedsRefresh])

  const { jsonText, textView, previewTruncated } = useMemo(() => {
    if (running || error || !result || (viewMode !== 'json' && viewMode !== 'text')) return { jsonText: '', textView: '', previewTruncated: false }
    const previewRows = viewMode === 'json' || viewMode === 'text'
      ? pageRows.slice(0, TEXT_PREVIEW_ROW_LIMIT)
      : []
    const previewTruncated = (viewMode === 'json' || viewMode === 'text') && pageRows.length > previewRows.length
    // JSON / 文本视图只在激活时生成预览，避免表格模式下为大结果集构造巨型字符串。
    const jsonText = viewMode === 'json'
      ? JSON.stringify(
          previewRows.map(r => Object.fromEntries(result.columns.map((c, i) => [c, r[i]]))),
          null,
          2,
        )
      : ''
    const textView = viewMode === 'text' ? (() => {
      const cols = result.columns
      const cell = (v: string | null) => (v === null ? 'NULL' : v)
      const widths = cols.map((c, ci) =>
        Math.max(c.length, 3, ...previewRows.map(r => cell(r[ci]).length)))
      const pad = (s: string, w: number) => s + ' '.repeat(Math.max(0, w - s.length))
      const head = cols.map((c, ci) => pad(c, widths[ci])).join('  ')
      const sep = widths.map(w => '-'.repeat(w)).join('  ')
      const body = previewRows.map(r => cols.map((_, ci) => pad(cell(r[ci]), widths[ci])).join('  ')).join('\n')
      return `${head}\n${sep}\n${body}`
    })() : ''

    return { jsonText, textView, previewTruncated }
  }, [running, error, result, viewMode, pageRows])

  // ──────────────────────────────────────────────
  // Early returns
  // ──────────────────────────────────────────────
  if (running) {
    return (
      <div className="result-placeholder">
        <Loader2 size={18} className="spin" />
        <span>执行中…</span>
      </div>
    )
  }

  if (error) {
    return (
      <div className="result-error">
        <AlertCircle size={15} className="result-error__icon" />
        <div className="result-error__msg">{error}</div>
      </div>
    )
  }

  if (!result) {
    return (
      <div className="result-placeholder">
        <span>按 {sc('sqlRunAll')} 执行查询</span>
      </div>
    )
  }

  // Non-SELECT result (INSERT/UPDATE/DELETE etc.)：头部已显示「影响 N 行」，此处仅给中性提示
  if (result.columns.length === 0) {
    return (
      <div className="result-placeholder">
        <span>执行完成，无结果集</span>
      </div>
    )
  }

  const hasEditable = !!editCtx
  const selectedCount = resultRowSelectionSize(selectedRows)


  // 行内详情目标行：优先聚焦单元格所在行，否则首个选中行
  const detailSourceRow = focusedCell?.absRow ?? (() => {
    for (const k of iterateResultRowSelection(selectedRows)) { const n = parseInt(k, 10); if (!isNaN(n)) return n }
    return null
  })()
  const detailRow = detailSourceRow === null ? null : visibleIndexOf(resultView, detailSourceRow)
  const formSourceIndex = sourceIndexAt(resultView, formIdx)

  return (
    <div className="result-wrap">
      {/* 结果操作栏（表格/JSON · 图表 · 导出）—— 传送到结果区页签行右侧 */}
      {result && (() => {
        const bar = (
          <div className="result-toolbar">
            <button className={`result-tbtn result-tbtn--icon${viewMode === 'form' ? ' active' : ''}`}
              disabled={detailRow === null && viewMode !== 'form'}
              onClick={() => { if (viewMode === 'form') setViewMode('grid'); else if (detailRow !== null) showForm(detailRow) }}
              data-tip={viewMode === 'form' ? '返回表格' : (detailRow === null ? '行详情（先选中一行）' : '行详情（表单视图）')}>
              <PanelRight size={14} />
            </button>
            {result.columns.length >= 2 && (
              <button className="result-tbtn result-tbtn--icon" onClick={() => setChartOpen(true)} data-tip="可视化图表">
                <BarChart2 size={14} />
              </button>
            )}
            <button className="result-tbtn result-tbtn--icon" onClick={copyAllResults}
              disabled={!filteredRows.length} data-tip="复制全部结果（含列名，Tab 分隔）">
              <Copy size={14} />
            </button>
            {/* 结果区下载按钮已移除：与工具栏「导出」重复，统一用工具栏导出（无 LIMIT 全量、流式） */}
          </div>
        )
        return toolbarSlot ? createPortal(bar, toolbarSlot) : bar
      })()}

      {/* K7 — 结果集过滤 & 排序（默认隐藏，Mod+F 触发；有过滤/排序时也显示） */}
      {(showFilter || filterText) && (
      <div style={{ display: 'flex', alignItems: 'center', gap: 6, padding: '4px 8px', borderBottom: '1px solid var(--border-subtle)', background: 'var(--surface)' }}>
        <Filter size={11} color="var(--text-muted)" />
        <input
          ref={filterInputRef}
          value={filterText}
          onChange={e => { setFilterText(e.target.value); setPage(0) }}
          onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); moveFilterMatch(e.shiftKey ? -1 : 1) } }}
          placeholder="过滤结果（不回库）..."
          style={{ flex: 1, padding: '3px 6px', borderRadius: 5, border: '1px solid var(--border)', background: 'var(--surface-2)', color: 'var(--text)', fontSize: 11 }}
        />
        <button aria-label="上一个匹配" title="上一个（Shift+Enter）" disabled={!filterText.trim() || !filteredRows.length} onClick={() => moveFilterMatch(-1)}><ChevronLeft size={13} /></button>
        <button aria-label="下一个匹配" title="下一个（Enter）" disabled={!filterText.trim() || !filteredRows.length} onClick={() => moveFilterMatch(1)}><ChevronRight size={13} /></button>
        <SearchableSelect
          value={String(filterCol)}
          onChange={v => setFilterCol(Number(v))}
          items={[{ value: '-1', label: '全列' }, ...result.columns.map((col, i) => ({ value: String(i), label: col }))]}
          width={130}
        />
        {filterText && (
          <button onClick={() => { setFilterText(''); setPage(0) }} style={{ color: 'var(--text-muted)', lineHeight: 0 }}>
            <X size={11} />
          </button>
        )}
        {filterText && (
          <span style={{ fontSize: 10, color: 'var(--text-muted)', whiteSpace: 'nowrap' }}>{filteredRows.length} 条</span>
        )}
        {sortCol >= 0 && (
          <button onClick={() => setSortCol(-1)} style={{ fontSize: 10, color: 'var(--accent)', display: 'flex', alignItems: 'center', gap: 2 }}>
            <ArrowUpDown size={10} /> 清除排序
          </button>
        )}
        <button onClick={() => { setShowFilter(false); setFilterText(''); setPage(0) }} data-tip="隐藏过滤（Mod+F 重新打开）"
          style={{ color: 'var(--text-muted)', lineHeight: 0, marginLeft: 'auto' }}>
          <X size={12} />
        </button>
      </div>
      )}

      {viewMode === 'json' || viewMode === 'text' ? (
      <div className="result-json-view" onContextMenu={(e) => { e.preventDefault(); setTextMenu({ x: e.clientX, y: e.clientY }) }}>
        <button className="result-json-copy"
          onClick={() => navigator.clipboard.writeText(viewMode === 'json' ? jsonText : textView).then(() => toast.success('已复制')).catch(() => {})}
          data-tip="复制">
          <Copy size={12} />复制
        </button>
        {previewTruncated && (
          <div className="result-preview-limit">
            当前预览前 {TEXT_PREVIEW_ROW_LIMIT} 行，共 {pageRows.length} 行；右键可复制全部。
          </div>
        )}
        <pre>{viewMode === 'json' ? jsonText : textView}</pre>
      </div>
      ) : viewMode === 'form' ? (
      <div className="result-form-view" onContextMenu={(e) => { e.preventDefault(); setTextMenu({ x: e.clientX, y: e.clientY }) }}>
        <div className="result-form-nav">
          <button className="result-pager__btn" disabled={formIdx <= 0} onClick={() => setFormIdx(0)} data-tip="首行"><ChevronsLeft size={14} /></button>
          <button className="result-pager__btn" disabled={formIdx <= 0} onClick={() => setFormIdx(i => Math.max(0, i - 1))} data-tip="上一行"><ChevronLeft size={14} /></button>
          <span className="result-form-pos">第 {Math.min(formIdx + 1, filteredRows.length)} / {filteredRows.length} 行</span>
          <button className="result-pager__btn" disabled={formIdx >= filteredRows.length - 1} onClick={() => setFormIdx(i => Math.min(filteredRows.length - 1, i + 1))} data-tip="下一行"><ChevronRight size={14} /></button>
          <button className="result-pager__btn" disabled={formIdx >= filteredRows.length - 1} onClick={() => setFormIdx(filteredRows.length - 1)} data-tip="末行"><ChevronsRight size={14} /></button>
          <button className="result-tbtn" style={{ marginLeft: 'auto' }} onClick={() => {
            const r = filteredRows[formIdx]
            if (r && result) navigator.clipboard.writeText(result.columns.map((c, i) => `${c}: ${r[i] ?? 'NULL'}`).join('\n')).then(() => toast.success('已复制该行')).catch(() => {})
          }}><Copy size={12} />复制此行</button>
        </div>
        <div className="result-form-body">
          {result.columns.map((c, i) => {
            const raw = filteredRows[formIdx]?.[i] ?? null
            const v = updateMap.has(`${formSourceIndex}-${i}`) ? updateMap.get(`${formSourceIndex}-${i}`)! : raw
            const isEditing = editing?.absRow === formSourceIndex && editing.col === i
            return (
              <div className="result-form-row" key={i}>
                <div className="result-form-key" title={c}>{c}</div>
                <div className={`result-form-val${v === null ? ' result-form-val--null' : ''}${hasEditable ? ' result-form-val--editable' : ''}`}
                  onDoubleClick={() => { if (hasEditable) startCellEdit(formSourceIndex, i, v ?? null) }}>
                  {isEditing ? (
                    <input ref={editInputRef} className="result-cell-input"
                      value={editing.val}
                      onChange={e => setEditing({ ...editing, val: e.target.value })}
                      onKeyDown={e => { if (e.key === 'Enter') commitCellEdit(); if (e.key === 'Escape') setEditing(null) }}
                      onBlur={commitCellEdit} />
                  ) : (v === null ? 'NULL' : v)}
                </div>
              </div>
            )
          })}
        </div>
      </div>
      ) : (
    <div className="result-table-scroll" ref={tableScrollRef} onScroll={onGridScroll}
      onMouseDown={e => { if (e.target === e.currentTarget) { setCellSel(null); setFocusedCell(null); setSelectedRows(emptyResultRowSelection()) } }}>
	        <table className="result-table" style={{ width: gridTableWidth, minWidth: gridTableWidth }}>
          <colgroup>
            <col style={{ width: 6, minWidth: 6 }} />
            {colOrder.map((ci, orderIdx) => {
              const w = colWidths.get(ci) ?? GRID_DEFAULT_COL_WIDTH
              return (
                <col
                  key={ci}
                  ref={el => { if (el) colElemRefs.current.set(orderIdx, el); else colElemRefs.current.delete(orderIdx) }}
                  style={{ width: w, minWidth: w }}
                />
              )
            })}
          </colgroup>
          <thead>
            <tr>
              <th className="result-th result-th--rownum" />
              {colOrder.map((ci, orderIdx) => {
                const col = result.columns[ci]
                const w = colWidths.get(ci) ?? GRID_DEFAULT_COL_WIDTH
                return (
                <th
                  key={ci}
                  className={`result-th${draggingCol === ci ? ' col-dragging' : ''}${dragOverCol === ci && draggingCol !== ci ? ' col-drag-over' : ''}`}
                  data-colidx={ci}
                  data-tip="点击排序 · 拖拽换列位 · 边缘拉宽"
                  onMouseDown={(e) => startColDrag(e, ci)}
                  style={{ cursor: draggingCol != null ? 'grabbing' : 'pointer', userSelect: 'none', position: 'sticky', top: 0, width: w, minWidth: w }}
                  onClick={() => {
                    if (sortCol === ci) {
                      if (sortAsc) setSortAsc(false)
                      else setSortCol(-1)
                    } else { setSortCol(ci); setSortAsc(true) }
                    setPage(0)
                  }}
                >
                  <span style={{ display: 'flex', alignItems: 'center', gap: 3 }}>
                    {col}
                    {sortCol === ci ? (
                      <span style={{ fontSize: 9, color: 'var(--accent)' }}>{sortAsc ? '▲' : '▼'}</span>
                    ) : (
                      <ArrowUpDown size={9} color="var(--border)" style={{ opacity: 0.5 }} />
                    )}
                  </span>
                  <div className="result-th-resizer" onMouseDown={e => startColResize(e, ci, orderIdx)} />
                </th>
                )
              })}
            </tr>
          </thead>
          <tbody>
            {virtualGrid.topPad > 0 && (
              <tr className="result-virtual-spacer" aria-hidden="true">
                <td colSpan={colOrder.length + 1} style={{ height: virtualGrid.topPad }} />
              </tr>
            )}
            {virtualGrid.rows.map(({ row, absRow, visibleIndex }) => {
              const rowKey = String(absRow)
              const isDeleted = deletedAbsRows.has(absRow)
            const isSelected = isResultRowSelected(selectedRows, rowKey)
                || Boolean(rowDragPreviewRange && visibleIndex >= rowDragPreviewRange.start && visibleIndex <= rowDragPreviewRange.end)

              return (
                <tr
                  key={absRow}
                  className={`result-tr${isDeleted ? ' result-tr--deleted' : ''}${isSelected ? ' result-tr--selected' : ''}`}
                >
                  <td
                    className="result-td result-td--rownum result-td--gutter"
                    data-tip="点击/拖拽选择行 · 双击查看详情 · 右键更多"
                    onMouseDown={(e) => onRownumMouseDown(absRow, visibleIndex, e)}
                    onMouseEnter={() => onRownumEnter(absRow, visibleIndex)}
                    onDoubleClick={() => showForm(visibleIndex)}
              onContextMenu={(e) => onRowCtxMenu(e, absRow)}
                  />
                  {/* 行号栏只留窄间隔，不显示序号 */}
                  {colOrder.map((ci, vi) => {
                    const cell = row[ci]
                    const isEditing = editing?.absRow === absRow && editing.col === ci
                    const stagedVal = updateMap.get(`${absRow}-${ci}`)
                    const displayVal = updateMap.has(`${absRow}-${ci}`) ? stagedVal : cell
                    const hasUpdate = updateMap.has(`${absRow}-${ci}`)
                    const w = colWidths.get(ci) ?? GRID_DEFAULT_COL_WIDTH
                    return (
                      <td
                        key={ci}
                        className={[
                          'result-td',
                          displayVal === null ? 'result-td--null' : '',
                          shouldPreviewCell(displayVal) ? 'result-td--previewable' : '',
                          hasEditable && !isDeleted ? 'result-td--editable' : '',
                          hasUpdate ? 'result-td--updated' : '',
                          cellInSel(visibleIndex, vi) ? 'result-td--cellsel' : '',
                        ].filter(Boolean).join(' ')}
                        style={{ width: w, maxWidth: w }}
                        onMouseDown={(e) => onCellMouseDown(e, visibleIndex, vi)}
                        onMouseEnter={() => onCellMouseEnter(visibleIndex, vi)}
                        onClick={(e) => {
                          if (isEditing) return
                          if (hasEditable && !isDeleted && openDateQuickFill(
                            e,
                            ci,
                            (nextValue) => saveCellValue(absRow, ci, nextValue),
                            () => startCellEdit(absRow, ci, displayVal ?? null),
                          )) return
                          scheduleCellPreview(
                            e,
                            displayVal,
                            result.columns[ci] ?? '',
                            hasEditable && !isDeleted ? (nextValue) => saveCellValue(absRow, ci, nextValue) : undefined,
                          )
                        }}
                        onDoubleClick={() => {
                          cancelCellPreview()
                          if (!hasEditable || isDeleted) return
                          startCellEdit(absRow, ci, displayVal ?? null)
                        }}
                        onContextMenu={(e) => handleCellCtxMenu(e, absRow, ci, false)}
                      >
                        {isEditing ? (
                          <input
                            ref={editInputRef}
                            className="result-cell-input"
                            value={editing.val}
                            onChange={(e) => setEditing({ ...editing, val: e.target.value })}
                            onKeyDown={(e) => {
                              if (e.key === 'Enter') commitCellEdit()
                              if (e.key === 'Escape') setEditing(null)
                            }}
                            onBlur={commitCellEdit}
                          />
                        ) : (
                          displayVal == null ? 'NULL' : displayVal
                        )}
                      </td>
                    )
                  })}
                </tr>
              )
            })}
            {virtualGrid.bottomPad > 0 && (
              <tr className="result-virtual-spacer" aria-hidden="true">
                <td colSpan={colOrder.length + 1} style={{ height: virtualGrid.bottomPad }} />
              </tr>
            )}

            {/* 暂存的 insert 行 */}
            {insertRows.map((ins) => {
              const isSelected = isResultRowSelected(selectedRows, ins.tempId)
              return (
                <tr
                  key={ins.tempId}
                  className={`result-tr result-tr--insert${isSelected ? ' result-tr--selected' : ''}`}
                >
                  <td className="result-td result-td--rownum result-td--new" data-tip="未提交的新增行">+</td>
                  {colOrder.map((ci) => {
                    const cell = ins.row[ci]
                    const w = colWidths.get(ci) ?? GRID_DEFAULT_COL_WIDTH
                    const isEditingInsert =
                      insertEditing?.tempId === ins.tempId && insertEditing.col === ci
                    return (
                      <td
                        key={ci}
                        className={`result-td result-td--editable${cell === null ? ' result-td--null' : ''}${shouldPreviewCell(cell) ? ' result-td--previewable' : ''}`}
                        style={{ width: w, maxWidth: w }}
                        onClick={(e) => {
                          if (saveLifecycle.busy || saveNeedsRefresh) return
                          if (isEditingInsert) return
                          if (openDateQuickFill(
                            e,
                            ci,
                            (nextValue) => {
                              if (saveLifecycle.busy || saveNeedsRefresh) return
                              setStagedChanges(prev => prev.map(change => {
                                if (change.type !== 'insert' || change.tempId !== ins.tempId) return change
                                const row = [...change.row]
                                row[ci] = nextValue
                                return { ...change, row }
                              }))
                            },
                            () => {
                              setInsertEditing({ tempId: ins.tempId, col: ci, val: cell ?? '', initialVal: cell ?? '' })
                              setTimeout(() => insertInputRef.current?.select(), 30)
                            },
                          )) return
                          scheduleCellPreview(e, cell, result.columns[ci] ?? '', (nextValue) => {
                            if (saveLifecycle.busy || saveNeedsRefresh) return
                            setStagedChanges(prev => prev.map(change => {
                              if (change.type !== 'insert' || change.tempId !== ins.tempId) return change
                              const row = [...change.row]
                              row[ci] = nextValue
                              return { ...change, row }
                            }))
                          })
                        }}
                        onDoubleClick={() => {
                          cancelCellPreview()
                          if (saveLifecycle.busy || saveNeedsRefresh) return
                          setInsertEditing({ tempId: ins.tempId, col: ci, val: cell ?? '', initialVal: cell ?? '' })
                          setTimeout(() => insertInputRef.current?.select(), 30)
                        }}
                        onContextMenu={(e) => handleCellCtxMenu(e, -1, ci, true, ins.tempId)}
                      >
                        {isEditingInsert ? (
                          <input
                            ref={insertInputRef}
                            className="result-cell-input"
                            value={insertEditing.val}
                            onChange={(e) =>
                              setInsertEditing({ ...insertEditing, val: e.target.value })
                            }
                            onKeyDown={(e) => {
                              if (e.key === 'Enter') commitInsertEdit()
                              if (e.key === 'Escape') setInsertEditing(null)
                            }}
                            onBlur={commitInsertEdit}
                          />
                        ) : (
                          cell === null ? 'NULL' : cell
                        )}
                      </td>
                    )
                  })}
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      )}

      {/* 状态栏 */}
      <div className="result-statusbar">
        {/* 左侧：编辑栏（无边框图标按钮 + hover 放大 + 提示） */}
        {hasEditable && (
          <span className="result-editbar">
            <button className="result-tbtn result-tbtn--icon" data-tip="新增行" disabled={committing || saveNeedsRefresh} onClick={addInsertRow}><Plus size={15} /></button>
            <button className="result-tbtn result-tbtn--icon" data-tip="删除选中行" disabled={selectedCount === 0 || committing || saveNeedsRefresh} onClick={deleteSelectedRows}><Minus size={15} /></button>
            <button className="result-tbtn result-tbtn--icon result-tbtn--ok" data-tip="提交变更" disabled={stagedChanges.length === 0 || committing || saveNeedsRefresh} onClick={commitAll}><Check size={15} /></button>
            <button className="result-tbtn result-tbtn--icon" data-tip="放弃变更" disabled={stagedChanges.length === 0 || committing} onClick={rollbackAll}><X size={15} /></button>
            {saveNeedsRefresh && <span className="result-editbar__count">保存结果待核实，请刷新后再编辑</span>}
            {stagedChanges.length > 0 && <span className="result-editbar__count">{stagedChanges.length} 项待提交</span>}
            {selectedCount > 0 && stagedChanges.length === 0 && <span className="result-editbar__count">已选 {selectedCount}</span>}
          </span>
        )}
        {/* 展示方式：点击向上弹出选择 */}
        <span className="result-viewmenu" onMouseDown={(e) => e.stopPropagation()}>
          <button className="result-viewmenu__btn" data-tip="切换展示方式" onClick={() => setViewMenuOpen(v => !v)}>
            {VIEW_LABELS[viewMode]}<ChevronUp size={12} />
          </button>
          {viewMenuOpen && (
            <div className="result-viewmenu__pop">
              {(['grid', 'json', 'text', 'form'] as const).map(v => (
                <button key={v} className={viewMode === v ? 'active' : ''} onClick={() => { setViewMode(v); setViewMenuOpen(false) }}>{VIEW_LABELS[v]}</button>
              ))}
            </div>
          )}
        </span>
        <RowLimitSelector limit={queryLimit} onChange={onQueryLimitChange ?? (() => {})} />
        {/* 右侧：行数 / 查询时间 */}
        <span style={{ marginLeft: 'auto', display: 'flex', alignItems: 'center', gap: 12 }}>
          <span className="result-statusbar__info">
            {selectedCount === 1
              ? `第 ${parseInt(iterateResultRowSelection(selectedRows).next().value ?? '0', 10) + 1} 行 共 ${result.rows.length} 行`
              : selectedCount > 1
              ? `选中 ${selectedCount} 行 共 ${result.rows.length} 行`
              : focusedCell
              ? `第 ${focusedCell.absRow + 1} 行 共 ${result.rows.length} 行`
              : `共 ${result.rows.length} 行`}
            {' · '}查询时间: {formatDuration(result.executionTimeMs)}
          </span>
        </span>
      </div>


      {/* 预览 SQL 模态 */}
      {previewOpen && result && editCtx && createPortal(
        <div
          className="modal-overlay"
          onMouseDown={(e) => { if (e.target === e.currentTarget) setPreviewOpen(false) }}
        >
          <div className="modal-box result-preview-modal">
            <div className="modal-header">
              <span className="modal-title">预览 SQL（{stagedChanges.length} 项变更）</span>
              <button className="modal-close" onClick={() => setPreviewOpen(false)}>✕</button>
            </div>
            <div style={{ flex: 1, overflow: 'auto', padding: '16px 20px' }}>
              <pre className="result-preview-sql">
                {stagedChanges
                  .map((c) => resultSql.buildChangeSql(c, result.columns, editCtx.schema, editCtx.table, editCtx.pkCols))
                  .join('\n')}
              </pre>
            </div>
            <div className="modal-footer">
              <button
                className="btn-primary"
                onClick={() => { setPreviewOpen(false); commitAll() }}
                disabled={committing || saveNeedsRefresh}
              >
                提交
              </button>
              <button className="btn-cancel" onClick={() => setPreviewOpen(false)}>
                关闭
              </button>
            </div>
          </div>
        </div>,
        document.body
      )}

      {/* 日期/时间字段快捷填值 */}
      {dateQuickFill && createPortal(
        <div
          className="date-quick-pop"
          style={{ left: dateQuickFill.x, top: dateQuickFill.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <div className="date-quick-pop__title" title={dateQuickFill.column}>
            {dateQuickFill.column}
          </div>
          <div className="date-quick-pop__actions">
            {(dateQuickFill.kind === 'datetime' || dateQuickFill.kind === 'time') && (
              <button className="date-quick-pop__item" onClick={() => applyDateQuickFill(dateQuickFill.kind === 'time' ? 'time' : 'datetime')}>
                <Clock size={13} />当前时间
              </button>
            )}
            {(dateQuickFill.kind === 'datetime' || dateQuickFill.kind === 'date') && (
              <button className="date-quick-pop__item" onClick={() => applyDateQuickFill('date')}>
                <CalendarDays size={13} />当前日期
              </button>
            )}
            <button className="date-quick-pop__item" onClick={() => { dateQuickFill.onManualEdit(); setDateQuickFill(null) }}>
              <Pencil size={13} />手动编辑
            </button>
            <button className="date-quick-pop__item date-quick-pop__item--muted" onClick={() => { dateQuickFill.onSave(null); setDateQuickFill(null) }}>
              <X size={13} />置为 NULL
            </button>
          </div>
        </div>,
        document.body
      )}

      {/* 右键菜单 */}
      {ctxMenu && createPortal(
        <div
          className="cell-ctx-menu"
          style={{ position: 'fixed', left: Math.min(ctxMenu.x, window.innerWidth - 200), top: Math.min(ctxMenu.y, window.innerHeight - 220), zIndex: 9999 }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          {hasEditable && (
            <button className="cell-ctx-menu__item" onClick={handleCtxSetNull}>
              <span>置为 NULL</span>
              {sc('tableSetNull') && <span className="ctx-item__shortcut">{sc('tableSetNull')}</span>}
            </button>
          )}
          <button className="cell-ctx-menu__item" onClick={handleCtxCopyCell}>
            <span>复制单元格</span>
            {sc('tableCopyCell') && <span className="ctx-item__shortcut">{sc('tableCopyCell')}</span>}
          </button>
          <button className="cell-ctx-menu__item" onClick={handleCtxCopyRow}>
            <span>复制行</span>
            {sc('tableCopyRow') && <span className="ctx-item__shortcut">{sc('tableCopyRow')}</span>}
          </button>
          <button className="cell-ctx-menu__item" onClick={() => {
            if (!ctxMenu || !result) return
            const { absRow, col, isStaged, tempId } = ctxMenu
            let cellVal: string | null = null
            if (isStaged && tempId) {
              const staged = stagedChanges.find(c => c.type === 'insert' && c.tempId === tempId)
              if (staged && staged.type === 'insert') cellVal = staged.row[col] ?? null
            } else {
              cellVal = result.rows[absRow]?.[col] ?? null
            }
            setBlobView({ value: cellVal, column: result.columns[col] ?? '' })
            setCtxMenu(null)
          }}>
            查看 BLOB / 大字段
          </button>
          {hasEditable && (
            <button className="cell-ctx-menu__item cell-ctx-menu__item--danger" onClick={handleCtxDeleteRow}>
              删除此行
            </button>
          )}
        </div>,
        document.body
      )}

      {/* 行号栏右键菜单（行级操作） */}
      {rowMenu && createPortal(
        <div className="cell-ctx-menu" style={{ position: 'fixed', left: Math.min(rowMenu.x, window.innerWidth - 220), top: Math.min(rowMenu.y, window.innerHeight - 240), zIndex: 9999 }}
          onMouseDown={(e) => e.stopPropagation()}>
          <div className="cell-ctx-menu__hint">已选 {resultRowSelectionSize(selectedRows)} 行</div>
          <button className="cell-ctx-menu__item" onClick={async () => {
            const first = (await collectSortedRowIndices(iterateResultRowSelection(selectedRows), result?.rows.length ?? 0))[0] ?? null
            if (first != null) showForm(Math.max(0, visibleIndexOf(resultView, first)))
            setRowMenu(null)
          }}>查看行详情</button>
          <button className="cell-ctx-menu__item" onClick={() => { copyRows(viewMode === 'json' ? 'json' : 'tsv'); setRowMenu(null) }}>
            <span>复制{viewMode === 'json' ? '（JSON）' : '（制表符）'}</span><span className="ctx-item__shortcut">{sc('tableCopyRow')}</span>
          </button>
          <button className="cell-ctx-menu__item cell-ctx-menu__sub-trigger"
            onMouseDown={(e) => {
              e.stopPropagation()
              const r = (e.currentTarget as HTMLElement).getBoundingClientRect()
              setRowMenuSub(prev => prev ? null : { x: r.right - 2, y: r.top - 4 })
            }}>
            <span>复制为</span><ChevronRightIcon size={12} />
          </button>
          {hasEditable && (
            <button className="cell-ctx-menu__item cell-ctx-menu__item--danger"
              onClick={() => { deleteSelectedRows(); setRowMenu(null) }}>
              删除选中行<span className="ctx-item__shortcut">{sc('tableDelRow')}</span>
            </button>
          )}
        </div>,
        document.body
      )}

      {/* 「复制为」子菜单：独立 portal + fixed 定位，避开父菜单 overflow:hidden 裁剪 */}
      {rowMenu && rowMenuSub && createPortal(
        <div className="cell-ctx-menu" style={{ position: 'fixed', left: Math.min(rowMenuSub.x, window.innerWidth - 120), top: Math.min(rowMenuSub.y, window.innerHeight - 160), zIndex: 10000 }}
          onMouseDown={(e) => e.stopPropagation()}>
          {(['csv', 'json', 'sql', 'md'] as const).map(f => (
            <button key={f} className="cell-ctx-menu__item" onClick={() => { copyRows(f); setRowMenu(null); setRowMenuSub(null) }}>
              {f.toUpperCase()}
            </button>
          ))}
        </div>,
        document.body
      )}

      {/* R7 — BLOB 查看器 */}
      {blobView && (
        <BlobViewPanel
          value={blobView.value}
          column={blobView.column}
          editable={Boolean(blobView.onSave)}
          onSave={blobView.onSave}
          onClose={() => setBlobView(null)}
        />
      )}

      {/* M3 — 图表 */}
      {chartOpen && result && (
        <ChartPanel
          columns={result.columns}
          rows={filteredRows}
          onClose={() => setChartOpen(false)}
        />
      )}

      {/* JSON / 文本 / 表单 视图右键复制菜单 */}
      {textMenu && createPortal(
        <div className="cell-ctx-menu"
          style={{ position: 'fixed', left: Math.min(textMenu.x, window.innerWidth - 180), top: Math.min(textMenu.y, window.innerHeight - 120), zIndex: 9999 }}
          onMouseDown={(e) => e.stopPropagation()}>
          <button className="cell-ctx-menu__item" onClick={() => { copyWindowSelection() || toast.info('未选中文本'); setTextMenu(null) }}>
            复制选中<span className="ctx-item__shortcut">{sc('tableCopyCell')}</span>
          </button>
          <button className="cell-ctx-menu__item" onClick={() => {
            const all = viewMode === 'json'
              ? JSON.stringify(pageRows.map(r => Object.fromEntries(result.columns.map((c, i) => [c, r[i]]))), null, 2)
              : viewMode === 'text'
                ? (() => {
                    const cell = (v: string | null) => (v === null ? 'NULL' : v)
                    const widths = result.columns.map((c, ci) =>
                      Math.max(c.length, 3, ...pageRows.map(r => cell(r[ci]).length)))
                    const pad = (s: string, w: number) => s + ' '.repeat(Math.max(0, w - s.length))
                    const head = result.columns.map((c, ci) => pad(c, widths[ci])).join('  ')
                    const sep = widths.map(w => '-'.repeat(w)).join('  ')
                    const body = pageRows.map(r => result.columns.map((_, ci) => pad(cell(r[ci]), widths[ci])).join('  ')).join('\n')
                    return `${head}\n${sep}\n${body}`
                  })()
                : result.columns.map((c, i) => `${c}: ${filteredRows[formIdx]?.[i] ?? 'NULL'}`).join('\n')
            navigator.clipboard.writeText(all).then(() => toast.success('已复制全部')).catch(() => {})
            setTextMenu(null)
          }}>复制全部</button>
        </div>,
        document.body
      )}
      {colDragPreview && createPortal(
        <div
          className="column-drag-preview"
          style={{ transform: `translate3d(${colDragPreview.x + 12}px, ${colDragPreview.y + 12}px, 0)` }}
        >
          <span className="column-drag-preview__icon">›_</span>
          <span className="column-drag-preview__label">{colDragPreview.title}</span>
        </div>,
        document.body
      )}
    </div>
  )
}
