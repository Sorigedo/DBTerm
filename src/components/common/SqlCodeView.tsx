import { useMemo, useRef } from 'react'
import CodeMirror from '@uiw/react-codemirror'
import { EditorView } from '@codemirror/view'
import { keymap } from '@codemirror/view'
import { openSearchPanel, search, searchKeymap } from '@codemirror/search'
import { EditorState, Prec } from '@codemirror/state'
import { sql, StandardSQL, MySQL, MariaSQL, PostgreSQL, SQLite, MSSQL } from '@codemirror/lang-sql'
import type { ConnType } from '../../types'
import { useSettingsStore } from '../../stores/settingsStore'
import { sqlHighlight } from '../../utils/sqlHighlight'
import { useWheelScroll, cmScroller } from '../../utils/wheelScroll'
import { copyText } from '../../utils/clipboard'

/**
 * 只读 SQL 代码查看器：与 SQL 编辑页 / 对象编辑页共用同一套关键词高亮（lang-sql + CSS 变量主题）。
 * 用于 DDL 预览等只读场景，保证高亮风格与编辑器完全一致。
 */

const _darkTheme = EditorView.theme({
  '&': { background: 'var(--surface)', color: 'var(--text)' },
  '.cm-scroller': { background: 'var(--surface)' },
  '.cm-content': { caretColor: 'var(--accent)' },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--accent)' },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground':
    { background: 'color-mix(in srgb, var(--accent) 38%, transparent) !important' },
  '.cm-content ::selection': { background: 'color-mix(in srgb, var(--accent) 38%, transparent) !important' },
  '.cm-selectionMatch': {
    background: 'color-mix(in srgb, var(--accent) 18%, transparent) !important',
    outline: '1px solid color-mix(in srgb, var(--accent) 30%, transparent)',
  },
  '.cm-searchMatch': {
    background: 'color-mix(in srgb, var(--warning) 20%, transparent) !important',
    outline: '1px solid color-mix(in srgb, var(--warning) 34%, transparent)',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    background: 'color-mix(in srgb, var(--warning) 32%, transparent) !important',
  },
  '.cm-activeLine': { background: 'rgba(255,255,255,0.03)' },
  '.cm-gutters': {
    background: 'var(--surface)', color: 'var(--text-muted)',
    border: 'none', borderRight: '1px solid var(--border-subtle)',
  },
  '.cm-gutter .cm-gutterElement': { padding: '0 6px' },
}, { dark: true })

const _lightTheme = EditorView.theme({
  '&': { background: 'var(--surface)', color: 'var(--text)' },
  '.cm-scroller': { background: 'var(--surface)' },
  '.cm-content': { caretColor: 'var(--accent)' },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: 'var(--accent)' },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground':
    { background: 'color-mix(in srgb, var(--accent) 24%, transparent) !important' },
  '.cm-content ::selection': { background: 'color-mix(in srgb, var(--accent) 24%, transparent) !important' },
  '.cm-selectionMatch': {
    background: 'color-mix(in srgb, var(--accent) 12%, transparent) !important',
    outline: '1px solid color-mix(in srgb, var(--accent) 22%, transparent)',
  },
  '.cm-searchMatch': {
    background: 'color-mix(in srgb, var(--warning) 18%, transparent) !important',
    outline: '1px solid color-mix(in srgb, var(--warning) 28%, transparent)',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    background: 'color-mix(in srgb, var(--warning) 28%, transparent) !important',
  },
  '.cm-activeLine': { background: 'rgba(0,0,0,0.03)' },
  '.cm-gutters': {
    background: 'var(--surface)', color: 'var(--text-muted)',
    border: 'none', borderRight: '1px solid var(--border-subtle)',
  },
  '.cm-gutter .cm-gutterElement': { padding: '0 6px' },
}, { dark: false })

export default function SqlCodeView({
  code, connType, lineNumbers = false, className, style, wrap = false, enableSearch = false, toggleSelectAll = false,
}: {
  code: string
  connType?: ConnType | string
  lineNumbers?: boolean
  className?: string
  style?: React.CSSProperties
  /** 是否自动换行；默认 false：长行不换行，底部横向滚动（DDL 预览的期望行为） */
  wrap?: boolean
  enableSearch?: boolean
  toggleSelectAll?: boolean
}) {
  const appColorScheme = useSettingsStore((s) => s.appColorScheme)
  const isDark = appColorScheme === 'dark'
    || (appColorScheme === 'system' && typeof window !== 'undefined'
        && window.matchMedia?.('(prefers-color-scheme: dark)').matches)

  // 不换行时滚轮驱动横向滚动条：统一规则（见 utils/wheelScroll）；换行时无横向溢出，规则自动不生效
  const wrapRef = useRef<HTMLDivElement>(null)
  useWheelScroll(wrapRef, { getScroller: cmScroller })

  const sqlExt = useMemo(() => {
    const dialect =
      connType === 'mysql' || connType === 'tidb' || connType === 'oceanBase' || connType === 'clickHouse' ? MySQL
      : connType === 'mariadb' ? MariaSQL
      : connType === 'postgres' || connType === 'kingBase' || connType === 'openGauss' || connType === 'duckdb' ? PostgreSQL
      : connType === 'sqlite' ? SQLite
      : connType === 'sqlServer' ? MSSQL
      : StandardSQL
    return sql({ dialect, upperCaseKeywords: true })
  }, [connType])

  const interactionExt = useMemo(() => [
    EditorState.phrases.of({ 'Find': '查找', 'Replace': '替换', 'next': '下一个', 'previous': '上一个', 'all': '全部', 'match case': '区分大小写', 'regexp': '正则表达式', 'by word': '全词匹配', 'replace': '替换', 'replace all': '全部替换', 'close': '关闭' }),
    EditorView.contentAttributes.of({
      tabindex: '0',
      role: 'textbox',
      'aria-readonly': 'true',
    }),
    Prec.highest(EditorView.domEventHandlers({
      mousedown(event, view) {
        if (event.target instanceof Element && event.target.closest('.cm-panels')) return false
        // editable=false 的 CodeMirror 默认不一定进入键盘焦点链，点击后主动聚焦。
        window.setTimeout(() => view.focus(), 0)
        return false
      },
      keydown(event, view) {
        if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return false
        const key = event.key.toLowerCase()
        if (key === 'a') {
          event.preventDefault()
          event.stopPropagation()
          const selection = view.state.selection.main
          const selectedAll = toggleSelectAll && selection.from === 0 && selection.to === view.state.doc.length
          view.dispatch({ selection: selectedAll ? { anchor: selection.head } : { anchor: 0, head: view.state.doc.length } })
          return true
        }
        if (key === 'f' && enableSearch) {
          event.preventDefault()
          event.stopPropagation()
          openSearchPanel(view)
          return true
        }
        if (key === 'c') {
          const text = view.state.selection.ranges
            .filter(range => !range.empty)
            .map(range => view.state.sliceDoc(range.from, range.to))
            .join('\n')
          if (!text) return false
          event.preventDefault()
          event.stopPropagation()
          void copyText(text).finally(() => view.focus())
          return true
        }
        return false
      },
    })),
  ], [enableSearch, toggleSelectAll])

  return (
    <div ref={wrapRef} style={{ display: 'contents' }}>
      <CodeMirror
        value={code}
        editable={false}
        readOnly
        className={className}
        style={style}
        extensions={[
          sqlExt,
          sqlHighlight,
          ...(enableSearch ? [search(), keymap.of(searchKeymap)] : []),
          interactionExt,
          ...(wrap ? [EditorView.lineWrapping] : []),
        ]}
        theme={isDark ? _darkTheme : _lightTheme}
        basicSetup={{
          lineNumbers,
          foldGutter: false,
          highlightActiveLine: false,
          highlightActiveLineGutter: false,
          autocompletion: false,
          searchKeymap: false,
        }}
      />
    </div>
  )
}
