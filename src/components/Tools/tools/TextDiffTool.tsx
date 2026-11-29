import { useEffect, useRef, useState, type ChangeEvent } from 'react'
import { MergeView } from '@codemirror/merge'
import { EditorState } from '@codemirror/state'
import { search, searchKeymap } from '@codemirror/search'
import { EditorView, highlightActiveLine, keymap, lineNumbers, placeholder } from '@codemirror/view'
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands'
import { ArrowDown, ArrowUp, Copy, FileInput, Save, Trash2 } from 'lucide-react'
import { toast } from '../../../stores/toastStore'
import { createDiffReport, nextDiffIndex } from './textDiff'
import './text-diff.css'

export default function TextDiffTool() {
  const host = useRef<HTMLDivElement>(null)
  const merge = useRef<MergeView | null>(null)
  const inputA = useRef<HTMLInputElement>(null)
  const inputB = useRef<HTMLInputElement>(null)
  const requestA = useRef(0)
  const requestB = useRef(0)
  const [names, setNames] = useState({ a: '', b: '' })
  const [info, setInfo] = useState({ count: 0, hasText: false })
  const [current, setCurrent] = useState(-1)

  useEffect(() => {
    if (!host.current) return
    let frame = 0
    const refresh = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const view = merge.current
        if (!view) return
        setInfo({ count: view.chunks.length, hasText: !!(view.a.state.doc.length || view.b.state.doc.length) })
        setCurrent(-1)
      })
    }
    const extensions = (label: string) => [
      lineNumbers(), highlightActiveLine(), history(), search({ top: true }), keymap.of([...searchKeymap, ...defaultKeymap, ...historyKeymap]),
      EditorState.phrases.of({ 'Find': '查找', 'Replace': '替换', 'next': '下一个', 'previous': '上一个', 'all': '全部', 'match case': '区分大小写', 'regexp': '正则表达式', 'by word': '全词匹配', 'replace': '替换', 'replace all': '全部替换', 'close': '关闭', 'Go to line': '跳转行', 'go': '跳转' }),
      placeholder('打开文件，或在此粘贴、编辑文本…'),
      EditorView.contentAttributes.of({ 'aria-label': label }),
      EditorView.updateListener.of(update => { if (update.docChanged) refresh() }),
      EditorView.theme({
        '&': { color: 'var(--text)', backgroundColor: 'var(--surface)' },
        '.cm-content': { fontFamily: 'var(--font-mono, monospace)', fontSize: '12px', caretColor: 'var(--accent)' },
        '.cm-gutters': { backgroundColor: 'var(--surface)', color: 'var(--text-muted)', borderColor: 'var(--border-subtle)' },
        '.cm-activeLine': { backgroundColor: 'var(--surface-hover)' },
        '.cm-cursor': { borderLeftColor: 'var(--accent)' },
        '&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection': { backgroundColor: 'color-mix(in srgb, var(--accent) 22%, transparent)' },
      }),
    ]
    const view = new MergeView({ parent: host.current, a: { doc: '', extensions: extensions('原始文本') }, b: { doc: '', extensions: extensions('修改后文本') }, highlightChanges: true, gutter: true, diffConfig: { scanLimit: 100000 } })
    merge.current = view
    return () => { requestA.current++; requestB.current++; cancelAnimationFrame(frame); merge.current = null; view.destroy() }
  }, [])

  const loadFile = async (side: 'a' | 'b', event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    const request = side === 'a' ? requestA : requestB
    const id = ++request.current
    try {
      const text = await file.text()
      const editor = merge.current?.[side]
      if (!editor || id !== request.current) return
      editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: text } })
      setNames(previous => ({ ...previous, [side]: file.name }))
    } catch (error) { if (id === request.current) toast.error('读取文件失败：' + String(error)) }
  }
  const navigate = (direction: 1 | -1) => {
    const view = merge.current
    if (!view) return
    const index = nextDiffIndex(current, view.chunks.length, direction)
    if (index < 0) return
    const chunk = view.chunks[index]
    const positionA = Math.min(chunk.fromA, view.a.state.doc.length)
    const positionB = Math.min(chunk.fromB, view.b.state.doc.length)
    view.a.dispatch({ selection: { anchor: positionA }, effects: EditorView.scrollIntoView(positionA, { y: 'center' }) })
    view.b.dispatch({ selection: { anchor: positionB }, effects: EditorView.scrollIntoView(positionB, { y: 'center' }) })
    setCurrent(index)
  }
  const report = () => {
    const view = merge.current
    return view ? createDiffReport(view.a.state.doc.toString(), view.b.state.doc.toString(), view.chunks) : ''
  }
  const copy = async () => {
    try { await navigator.clipboard.writeText(report()); toast.success('已复制对比结果') }
    catch { toast.error('复制失败') }
  }
  const save = () => {
    const url = URL.createObjectURL(new Blob([report()], { type: 'text/plain;charset=utf-8' }))
    const link = document.createElement('a')
    link.href = url; link.download = 'diff.txt'; link.click()
    window.setTimeout(() => URL.revokeObjectURL(url), 0)
    toast.success('已保存对比结果')
  }
  const clear = () => {
    requestA.current++; requestB.current++
    const view = merge.current
    if (!view) return
    for (const editor of [view.a, view.b]) editor.dispatch({ changes: { from: 0, to: editor.state.doc.length } })
    setNames({ a: '', b: '' })
  }
  return <div className="text-diff-tool">
    <div className="text-diff-toolbar"><span className="text-diff-status" role="status">{info.count ? (current >= 0 ? (current + 1) + ' / ' : '') + info.count + ' 处差异' : info.hasText ? '两侧内容一致' : '打开文件或粘贴文本进行对比'}</span>
      <div className="text-diff-navigation"><button onClick={() => navigate(-1)} disabled={!info.count} title="上一个差异"><ArrowUp size={14} />上一个</button><button onClick={() => navigate(1)} disabled={!info.count} title="下一个差异"><ArrowDown size={14} />下一个</button></div>
    </div>
    <div className="text-diff-panel">
      <div className="text-diff-headings">{(['a', 'b'] as const).map(side => <div key={side}><span><strong>{side === 'a' ? '原始文本' : '修改后文本'}</strong><small title={names[side]}>{names[side] || '直接粘贴或编辑'}</small></span><button onClick={() => (side === 'a' ? inputA : inputB).current?.click()}><FileInput size={14} />打开文件</button><input ref={side === 'a' ? inputA : inputB} type="file" aria-label={side === 'a' ? '打开原始文件' : '打开修改后文件'} onChange={event => loadFile(side, event)} hidden /></div>)}</div>
      <div ref={host} className="text-diff-editors" />
    </div>
    <div className="text-diff-footer"><span className="text-diff-legend"><i className="text-diff-legend--deleted" />原始 / 删除<i className="text-diff-legend--inserted" />修改 / 新增</span><div><button onClick={copy} disabled={!info.hasText}><Copy size={13} />复制</button><button onClick={save} disabled={!info.hasText}><Save size={13} />保存本地</button><button onClick={clear} disabled={!info.hasText}><Trash2 size={13} />清空</button></div></div>
  </div>
}
