import MarkdownIt from 'markdown-it'
import { ChevronDown, Check, ArrowRight, Download, FileDown, FileInput, FileSpreadsheet, FileText, FileType2, FolderOpen, Loader2, Presentation, RefreshCw, Save, Settings2, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type ChangeEvent } from 'react'
import { createPortal } from 'react-dom'
import { toast } from '../../../stores/toastStore'
import './document-convert.css'

const A4_WIDTH_PX = 794
const A4_HEIGHT_PX = Math.round(A4_WIDTH_PX * 297 / 210)
const PDF_PAGE_WIDTH_MM = 210
const PDF_PAGE_HEIGHT_MM = 297
const BODY_PADDING_TOP_PX = 68
const BODY_PADDING_BOTTOM_PX = 72
const BODY_CONTENT_HEIGHT_PX = A4_HEIGHT_PX - BODY_PADDING_TOP_PX - BODY_PADDING_BOTTOM_PX
const PAGE_FIT_TOLERANCE_PX = 3

const DOC_TO_PDF_EXTS = ['doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'csv', 'html', 'htm', 'rtf', 'odt', 'ods', 'odp', 'md', 'markdown']
const PDF_TARGETS = ['docx', 'txt']
const TEXT_EXTS = ['md', 'markdown', 'txt']

const markdown = new MarkdownIt({ html: false, linkify: true, typographer: true })

// Mermaid blocks are rendered to inline SVG before the document is paginated.
// Keeping the source in a <pre> gives us a readable fallback if Mermaid rejects
// a diagram (for example, because the source contains a syntax error).
markdown.renderer.rules.fence = (tokens, index) => {
  const token = tokens[index]
  const language = token.info.trim().split(/\s+/)[0]?.toLowerCase()
  const code = markdown.utils.escapeHtml(token.content)
  if (language === 'mermaid') {
    return `<div class="mdpdf-mermaid"><pre>${code}</pre></div>\n`
  }
  const className = language ? ` class="language-${markdown.utils.escapeHtml(language)}"` : ''
  return `<pre><code${className}>${code}</code></pre>\n`
}

let mermaidRenderId = 0

async function renderMermaidBlocks(html: string) {
  const holder = document.createElement('div')
  holder.innerHTML = html
  const blocks = Array.from(holder.querySelectorAll<HTMLElement>('.mdpdf-mermaid'))
  if (blocks.length === 0) return html

  const { default: mermaid } = await import('mermaid')
  mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: 'base' })
  for (const block of blocks) {
    const source = block.querySelector('pre')?.textContent?.trim() || ''
    if (!source) continue
    try {
      const result = await mermaid.render(`mdpdf-mermaid-${++mermaidRenderId}`, source)
      block.innerHTML = result.svg
      block.classList.add('is-rendered')
    } catch {
      // Leave the original source visible as a useful fallback.
      block.classList.add('is-error')
    }
  }
  return holder.innerHTML
}

type ConvertResult = {
  path: string
  engine: string
}

type ConverterProbe = {
  available: boolean
  path: string | null
  message: string
}

type ConverterInstallProgress = {
  component: string
  stage: string
  downloaded: number
  total: number
  done: boolean
  error: string | null
}

function isTauri() {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

function baseName(path: string) {
  return path.split(/[\\/]/).pop() || ''
}

function extName(path: string) {
  const match = baseName(path).match(/\.([^.]+)$/)
  return match?.[1]?.toLowerCase() || ''
}

function stripExt(path: string) {
  return baseName(path).replace(/\.[^.]+$/, '')
}

function replaceExt(path: string, ext: string) {
  const cleanExt = ext.replace(/^\./, '')
  return path.replace(/\.[^./\\]+$/, '') + `.${cleanExt}`
}

function escapeFileName(value: string) {
  const name = value.trim().replace(/[\\/:*?"<>|]+/g, '-').replace(/\s+/g, '-')
  return name || 'document'
}

function firstHeading(source: string) {
  const match = source.match(/^#\s+(.+?)\s*$/m)
  return match?.[1]?.trim() || ''
}

function styledSourceToHtml(source: string, sourceName: string) {
  const ext = extName(sourceName)
  if (ext === 'txt') {
    const escaped = source.replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch] || ch))
    return `<pre>${escaped}</pre>`
  }
  return markdown.render(source)
}

function createWatermarkImage({ text, columns, rows, angle, opacity, color }: {
  text: string
  columns: number
  rows: number
  angle: number
  opacity: number
  color: string
}) {
  const scale = 2
  const canvas = document.createElement('canvas')
  canvas.width = A4_WIDTH_PX * scale
  canvas.height = A4_HEIGHT_PX * scale
  try {
    const ctx = canvas.getContext('2d')
    if (!ctx) return ''
    ctx.scale(scale, scale)
    ctx.fillStyle = color
    ctx.globalAlpha = opacity
    ctx.font = '700 30px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    const radians = angle * Math.PI / 180
    for (let row = 0; row < rows; row += 1) {
      for (let column = 0; column < columns; column += 1) {
        const x = (column + 0.5) * A4_WIDTH_PX / columns
        const y = (row + 0.5) * A4_HEIGHT_PX / rows
        ctx.save()
        ctx.translate(x, y)
        ctx.rotate(radians)
        ctx.fillText(text, 0, 0)
        ctx.restore()
      }
    }
    return canvas.toDataURL('image/png')
  } finally {
    canvas.width = 0
    canvas.height = 0
  }
}

function createCoverImage({ title, subtitle, coverBg, coverTextColor, watermark }: {
  title: string
  subtitle: string
  coverBg: string
  coverTextColor: string
  watermark: { enabled: boolean; text: string; columns: number; rows: number; angle: number; opacity: number }
}) {
  const scale = 2
  const canvas = document.createElement('canvas')
  canvas.width = A4_WIDTH_PX * scale
  canvas.height = A4_HEIGHT_PX * scale
  try {
    const ctx = canvas.getContext('2d')
    if (!ctx) return ''
    ctx.scale(scale, scale)
    ctx.fillStyle = coverBg
    ctx.fillRect(0, 0, A4_WIDTH_PX, A4_HEIGHT_PX)
    ctx.fillStyle = coverTextColor
    ctx.globalAlpha = 0.14
    ctx.fillRect(A4_WIDTH_PX * 0.71, 0, A4_WIDTH_PX * 0.29, A4_HEIGHT_PX)

    if (watermark.enabled && watermark.text.trim()) {
      ctx.save()
      ctx.fillStyle = coverTextColor
      ctx.globalAlpha = Math.min(watermark.opacity + 0.02, 0.18)
      ctx.font = '700 30px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif'
      ctx.textAlign = 'center'
      ctx.textBaseline = 'middle'
      const radians = watermark.angle * Math.PI / 180
      for (let row = 0; row < watermark.rows; row += 1) {
        for (let column = 0; column < watermark.columns; column += 1) {
          const x = (column + 0.5) * A4_WIDTH_PX / watermark.columns
          const y = (row + 0.5) * A4_HEIGHT_PX / watermark.rows
          ctx.save()
          ctx.translate(x, y)
          ctx.rotate(radians)
          ctx.fillText(watermark.text, 0, 0)
          ctx.restore()
        }
      }
      ctx.restore()
    }

    ctx.globalAlpha = 1
    ctx.fillStyle = coverTextColor
    ctx.fillRect(106, 210, 68, 5)
    ctx.font = '700 40px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif'
    const maxWidth = 570
    const words = title.split('')
    const lines: string[] = []
    let line = ''
    for (const word of words) {
      const next = `${line}${word}`
      if (ctx.measureText(next).width > maxWidth && line) {
        lines.push(line)
        line = word
      } else {
        line = next
      }
    }
    if (line) lines.push(line)
    lines.slice(0, 4).forEach((item, index) => ctx.fillText(item, 106, 330 + index * 54))
    ctx.globalAlpha = 0.86
    ctx.font = '650 18px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif'
    ctx.fillText(subtitle || new Date().toLocaleDateString('zh-CN'), 106, 330 + Math.min(lines.length, 4) * 54 + 38)
    return canvas.toDataURL('image/png')
  } finally {
    canvas.width = 0
    canvas.height = 0
  }
}

type PaginationState = {
  root: HTMLDivElement
  page: HTMLElement
  article: HTMLElement
}

function createBodyPageElement() {
  const page = document.createElement('main')
  page.className = 'mdpdf-body-page'
  const article = document.createElement('article')
  article.className = 'mdpdf-body-content'
  page.appendChild(article)
  return { page, article }
}

function addBodyPage(state: Pick<PaginationState, 'root'>) {
  const { page, article } = createBodyPageElement()
  state.root.appendChild(page)
  return { page, article }
}

function pageFits(article: HTMLElement) {
  return article.scrollHeight <= BODY_CONTENT_HEIGHT_PX + PAGE_FIT_TOLERANCE_PX
}

function appendElementToCurrentPage(state: PaginationState, element: HTMLElement) {
  state.article.appendChild(element)
  if (pageFits(state.article)) return true
  state.article.removeChild(element)
  return false
}

function moveToNextPage(state: PaginationState) {
  const next = addBodyPage(state)
  state.page = next.page
  state.article = next.article
}

function makePreSlice(original: HTMLElement, lines: string[]) {
  const pre = original.cloneNode(false) as HTMLElement
  const code = original.querySelector('code')
  if (code) {
    const codeClone = code.cloneNode(false) as HTMLElement
    codeClone.textContent = lines.join('\n')
    pre.appendChild(codeClone)
  } else {
    pre.textContent = lines.join('\n')
  }
  return pre
}

function appendSplitPre(state: PaginationState, original: HTMLElement) {
  const lines = (original.textContent || '').split('\n')
  let lineIndex = 0
  let chunk: string[] = []
  let working: HTMLElement | null = null

  while (lineIndex < lines.length) {
    const candidateChunk = [...chunk, lines[lineIndex]]
    const candidate = makePreSlice(original, candidateChunk)
    if (working) {
      working.replaceWith(candidate)
    } else {
      state.article.appendChild(candidate)
    }

    if (pageFits(state.article)) {
      working = candidate
      chunk = candidateChunk
      lineIndex += 1
      continue
    }

    candidate.remove()
    if (working) {
      state.article.appendChild(working)
      moveToNextPage(state)
      working = null
      chunk = []
      continue
    }
    if (state.article.childElementCount > 0) {
      moveToNextPage(state)
      continue
    }
    state.article.appendChild(makePreSlice(original, [lines[lineIndex]]))
    lineIndex += 1
    if (lineIndex < lines.length) moveToNextPage(state)
  }
}

function makeTableSlice(original: HTMLTableElement, rows: HTMLTableRowElement[]) {
  const table = original.cloneNode(false) as HTMLTableElement
  const caption = original.querySelector(':scope > caption')
  const colgroup = original.querySelector(':scope > colgroup')
  const thead = original.querySelector(':scope > thead')
  if (caption) table.appendChild(caption.cloneNode(true))
  if (colgroup) table.appendChild(colgroup.cloneNode(true))
  if (thead) table.appendChild(thead.cloneNode(true))
  const tbody = document.createElement('tbody')
  rows.forEach(row => tbody.appendChild(row.cloneNode(true)))
  table.appendChild(tbody)
  return table
}

function appendSplitTable(state: PaginationState, original: HTMLTableElement) {
  const rows = Array.from(original.querySelectorAll(':scope > tbody > tr, :scope > tr')) as HTMLTableRowElement[]
  if (rows.length === 0) {
    appendElementToCurrentPage(state, original.cloneNode(true) as HTMLElement)
    return
  }

  let rowIndex = 0
  let chunk: HTMLTableRowElement[] = []
  let working: HTMLElement | null = null

  while (rowIndex < rows.length) {
    const candidateChunk = [...chunk, rows[rowIndex]]
    const candidate = makeTableSlice(original, candidateChunk)
    if (working) {
      working.replaceWith(candidate)
    } else {
      state.article.appendChild(candidate)
    }

    if (pageFits(state.article)) {
      working = candidate
      chunk = candidateChunk
      rowIndex += 1
      continue
    }

    candidate.remove()
    if (working) {
      state.article.appendChild(working)
      moveToNextPage(state)
      working = null
      chunk = []
      continue
    }
    if (state.article.childElementCount > 0) {
      moveToNextPage(state)
      continue
    }
    state.article.appendChild(makeTableSlice(original, [rows[rowIndex]]))
    rowIndex += 1
    if (rowIndex < rows.length) moveToNextPage(state)
  }
}

function makeListSlice(original: HTMLElement, items: HTMLElement[]) {
  const list = original.cloneNode(false) as HTMLElement
  items.forEach(item => list.appendChild(item.cloneNode(true)))
  return list
}

function appendSplitList(state: PaginationState, original: HTMLElement) {
  const items = Array.from(original.children) as HTMLElement[]
  if (items.length === 0) {
    appendElementToCurrentPage(state, original.cloneNode(true) as HTMLElement)
    return
  }

  let itemIndex = 0
  let chunk: HTMLElement[] = []
  let working: HTMLElement | null = null

  while (itemIndex < items.length) {
    const candidateChunk = [...chunk, items[itemIndex]]
    const candidate = makeListSlice(original, candidateChunk)
    if (working) {
      working.replaceWith(candidate)
    } else {
      state.article.appendChild(candidate)
    }

    if (pageFits(state.article)) {
      working = candidate
      chunk = candidateChunk
      itemIndex += 1
      continue
    }

    candidate.remove()
    if (working) {
      state.article.appendChild(working)
      moveToNextPage(state)
      working = null
      chunk = []
      continue
    }
    if (state.article.childElementCount > 0) {
      moveToNextPage(state)
      continue
    }
    state.article.appendChild(makeListSlice(original, [items[itemIndex]]))
    itemIndex += 1
    if (itemIndex < items.length) moveToNextPage(state)
  }
}

function appendPaginatedBlock(state: PaginationState, original: HTMLElement) {
  const tag = original.tagName.toLowerCase()
  const clone = original.cloneNode(true) as HTMLElement
  if (appendElementToCurrentPage(state, clone)) return

  if (tag === 'pre') {
    appendSplitPre(state, original)
    return
  }
  if (tag === 'table') {
    appendSplitTable(state, original as HTMLTableElement)
    return
  }
  if (tag === 'ul' || tag === 'ol') {
    appendSplitList(state, original)
    return
  }

  if (state.article.childElementCount > 0) moveToNextPage(state)
  state.article.appendChild(original.cloneNode(true) as HTMLElement)
}

function createPaginatedDocument(sourceNode: HTMLElement, host: HTMLElement) {
  const root = document.createElement('div')
  root.className = 'mdpdf-document mdpdf-document--paged'
  host.appendChild(root)
  const first = addBodyPage({ root })
  const state: PaginationState = { root, page: first.page, article: first.article }

  Array.from(sourceNode.childNodes).forEach(node => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.textContent?.trim()
      if (!text) return
      const paragraph = document.createElement('p')
      paragraph.textContent = text
      appendPaginatedBlock(state, paragraph)
      return
    }
    if (node.nodeType === Node.ELEMENT_NODE) {
      appendPaginatedBlock(state, node as HTMLElement)
    }
  })

  const pages = Array.from(root.querySelectorAll<HTMLElement>('.mdpdf-body-page'))
  const lastPage = pages[pages.length - 1]
  if (lastPage && pages.length > 1 && !lastPage.querySelector('.mdpdf-body-content')?.childElementCount) {
    lastPage.remove()
  }
  return root
}

function DocumentView({ html, preview = false }: {
  html: string
  preview?: boolean
}) {
  return (
    <div className={preview ? 'mdpdf-document mdpdf-document--preview' : 'mdpdf-document'}>
      <main className="mdpdf-body-page">
        <article className="mdpdf-body-content" dangerouslySetInnerHTML={{ __html: html }} />
      </main>
    </div>
  )
}

function targetOptionsForSource(ext: string) {
  if (!ext) return []
  if (ext === 'pdf') return PDF_TARGETS
  if (DOC_TO_PDF_EXTS.includes(ext)) return ['pdf']
  return ['pdf']
}

function formatLabel(ext: string) {
  if (ext === 'pdf') return 'PDF 文档'
  if (ext === 'docx') return 'Word 文档'
  if (ext === 'xlsx') return 'Excel 工作簿'
  if (ext === 'pptx') return 'PPT 演示文稿'
  if (ext === 'txt') return 'TXT 文本'
  return ext.toUpperCase()
}

function targetIcon(ext: string) {
  if (ext === 'xlsx') return <FileSpreadsheet size={15} />
  if (ext === 'pptx') return <Presentation size={15} />
  if (ext === 'txt') return <FileText size={15} />
  return <FileType2 size={15} />
}

function ConverterMissingModal({ installing, progress, onClose, onInstall, onRetry }: {
  installing: boolean
  progress: ConverterInstallProgress | null
  onClose: () => void
  onInstall: () => void
  onRetry: () => void
}) {
  const openFolder = async () => {
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      const path = await invoke<string>('open_document_converter_dir')
      toast.success(`组件目录：${path}`)
    } catch (error) {
      toast.error(`打开组件目录失败：${String(error)}`)
    }
  }

  const percent = progress?.total ? Math.min(100, Math.round(progress.downloaded / progress.total * 100)) : null
  const sizeText = progress
    ? progress.total > 0
      ? `${(progress.downloaded / 1024 / 1024).toFixed(1)} / ${(progress.total / 1024 / 1024).toFixed(1)} MB`
      : progress.stage
    : '等待安装'

  return createPortal(
    <div className="docconvert-modal-mask" onMouseDown={event => event.target === event.currentTarget && !installing && onClose()}>
      <div className="docconvert-modal" role="dialog" aria-modal="true" aria-label="文档转换组件">
        <div className="docconvert-modal__head">
          <div>
            <strong>本地文档转换组件</strong>
            <span>Office / PDF 转换使用本地组件。可先重新检测；需要安装时，组件会下载到 DBTerm 组件目录。</span>
          </div>
          <button onClick={onClose} aria-label="关闭" disabled={installing}><X size={16} /></button>
        </div>

        <div className="docconvert-modal__body">
          <div className="docconvert-install-panel">
            <div className="docconvert-install-panel__top">
              <div>
                <strong>{progress?.component || '文档转换组件'}</strong>
                <span>{progress?.stage || '将安装 LibreOffice；Windows 会同时安装 Poppler。'}</span>
              </div>
              <small>{sizeText}</small>
            </div>
            <div className={`docconvert-install-progress${percent === null && installing ? ' is-indeterminate' : ''}`}>
              <div style={percent === null ? undefined : { width: `${percent}%` }} />
            </div>
            {progress?.error && <p className="docconvert-install-error">{progress.error}</p>}
          </div>

          <div className="docconvert-modal__actions">
            <button className="primary" onClick={onInstall} disabled={installing}>
              {installing ? <Loader2 size={14} className="spin" /> : <Download size={14} />}
              {installing ? '正在安装...' : '立即安装转换组件'}
            </button>
            <button onClick={onRetry} disabled={installing}><RefreshCw size={14} />重新检测</button>
            <button onClick={openFolder} disabled={installing}><FolderOpen size={14} />打开组件目录</button>
          </div>
        </div>
      </div>
    </div>,
    document.body,
  )
}

export function DocumentConvertTool() {
  const fileInputRef = useRef<HTMLInputElement>(null)
  const exportRef = useRef<HTMLDivElement>(null)
  const [source, setSource] = useState('')
  const [sourceName, setSourceName] = useState('')
  const [hasDraft] = useState(() => Boolean(localStorage.getItem('tool-mdpdf-draft')))
  const [inputPath, setInputPath] = useState('')
  const [outputPath, setOutputPath] = useState('')
  const [lastOutputPath, setLastOutputPath] = useState('')
  const [targetFormat, setTargetFormat] = useState('pdf')
  const [title, setTitle] = useState('')
  const [subtitle, setSubtitle] = useState('文档转 PDF')
  const [coverBg, setCoverBg] = useState('#172b3f')
  const [coverTextColor, setCoverTextColor] = useState('#ffffff')
  const [enhancedPdf, setEnhancedPdf] = useState(true)
  const [watermarkEnabled, setWatermarkEnabled] = useState(false)
  const [watermarkText, setWatermarkText] = useState('')
  const [watermarkRows, setWatermarkRows] = useState(5)
  const [watermarkColumns, setWatermarkColumns] = useState(2)
  const [watermarkAngle, setWatermarkAngle] = useState(29)
  const [watermarkOpacity, setWatermarkOpacity] = useState(0.06)
  const [busy, setBusy] = useState(false)
  const [converterModalOpen, setConverterModalOpen] = useState(false)
  const [converterInstalling, setConverterInstalling] = useState(false)
  const [converterInstallProgress, setConverterInstallProgress] = useState<ConverterInstallProgress | null>(null)

  const inputExt = extName(inputPath || sourceName)
  const targetOptions = useMemo(() => targetOptionsForSource(inputExt), [inputExt])
  const hasSelectedSource = Boolean(inputPath || sourceName)
  const canUseTextPdf = targetFormat === 'pdf' && hasSelectedSource && TEXT_EXTS.includes(inputExt)
  const [renderedHtml, setRenderedHtml] = useState('')
  const effectiveTitle = title.trim() || firstHeading(source) || stripExt(sourceName || inputPath) || '文档'
  const sourceDisplayName = hasSelectedSource ? baseName(inputPath || sourceName) : '选择文件'
  const sourceDisplayPath = hasSelectedSource ? (inputPath || sourceName) : 'Word、Excel、PPT、PDF、Markdown、TXT、CSV、HTML'
  const outputDisplayPath = outputPath || '请选择保存路径'
  const sourceFormatLabel = inputExt ? inputExt.toUpperCase() : '自动识别'
  const watermark = {
    enabled: watermarkEnabled,
    text: watermarkText,
    columns: watermarkColumns,
    rows: watermarkRows,
    angle: watermarkAngle,
    opacity: watermarkOpacity,
  }

  useEffect(() => {
    if (!targetOptions.includes(targetFormat)) setTargetFormat(targetOptions[0] ?? 'pdf')
  }, [targetFormat, targetOptions])

  useEffect(() => {
    setOutputPath('')
    setLastOutputPath('')
  }, [inputPath, sourceName, targetFormat])

  useEffect(() => {
    if (!isTauri()) return
    let disposed = false
    let unlisten: (() => void) | null = null
    import('@tauri-apps/api/event')
      .then(({ listen }) => listen<ConverterInstallProgress>('document-converter-install-progress', event => {
        if (disposed) return
        setConverterInstallProgress(event.payload)
        if (event.payload.done) {
          setConverterInstalling(false)
          if (event.payload.error) {
            toast.error(`组件安装失败：${event.payload.error}`)
          }
        }
      }))
      .then(fn => {
        if (disposed) fn()
        else unlisten = fn
      })
      .catch(() => {})
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [])

  const setStyledSource = (content: string, name = '') => {
    setSource(content)
    setSourceName(name)
    setTitle(firstHeading(content) || stripExt(name))
    localStorage.setItem('tool-mdpdf-draft', content)
  }

  const onFileInput = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0]
    event.target.value = ''
    if (!file) return
    if (!TEXT_EXTS.includes(extName(file.name))) {
      toast.error('Office / PDF 文件请在桌面应用中转换')
      return
    }
    setStyledSource(await file.text(), file.name)
    setInputPath('')
    setOutputPath('')
    setTargetFormat('pdf')
    toast.success(`已导入：${file.name}`)
  }

  const pickConvertFile = async () => {
    if (!isTauri()) {
      fileInputRef.current?.click()
      return
    }
    try {
      const { open } = await import('@tauri-apps/plugin-dialog')
      const selected = await open({
        multiple: false,
        title: '选择要转换的文档',
        filters: [{ name: '文档文件', extensions: ['pdf', ...DOC_TO_PDF_EXTS] }],
      })
      const path = Array.isArray(selected) ? selected[0] : selected
      if (!path) return
      setSource('')
      setRenderedHtml('')
      setInputPath(path)
      setSourceName(path)
      setOutputPath('')
      const ext = extName(path)
      const opts = targetOptionsForSource(ext)
      setTargetFormat(opts[0] ?? 'pdf')
      if (TEXT_EXTS.includes(ext)) {
        const { invoke } = await import('@tauri-apps/api/core')
        const content = await invoke<string>('read_local_file', { path })
        setStyledSource(content, path)
      } else {
        setSource('')
        setRenderedHtml('')
      }
    } catch (error) {
      toast.error(`选择失败：${String(error)}`)
    }
  }

  const defaultOutputPath = (format = targetFormat) => {
    if (inputPath) return replaceExt(inputPath, format)
    const base = escapeFileName(effectiveTitle || stripExt(sourceName || inputPath) || 'document')
    return `${base}.${format}`
  }

  const chooseOutputPath = async () => {
    if (!hasSelectedSource) {
      toast.error('请先选择源文件')
      return ''
    }
    if (!isTauri()) {
      const fallback = defaultOutputPath(targetFormat)
      setOutputPath(fallback)
      return fallback
    }
    try {
      const { save } = await import('@tauri-apps/plugin-dialog')
      const path = await save({
        title: '选择保存路径',
        defaultPath: outputPath || defaultOutputPath(targetFormat),
        filters: [{ name: formatLabel(targetFormat), extensions: [targetFormat] }],
      })
      if (!path) return ''
      setOutputPath(path)
      return path
    } catch (error) {
      toast.error(`选择保存路径失败：${String(error)}`)
      return ''
    }
  }

  const openOutputFolder = async () => {
    const path = lastOutputPath || outputPath
    if (!path) return
    if (!isTauri()) return
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      await invoke('reveal_in_folder', { filePath: path })
    } catch (error) {
      toast.error(`打开目录失败：${String(error)}`)
    }
  }

  const exportStyledPdf = async (selectedOutputPath?: string) => {
    if (!source.trim()) {
      toast.error('请先选择或输入 Markdown / TXT')
      return
    }
    const finalOutputPath = selectedOutputPath || outputPath || await chooseOutputPath()
    if (!finalOutputPath) return
    setBusy(true)
    let paginatedDoc: HTMLElement | null = null
    try {
      const html = await renderMermaidBlocks(styledSourceToHtml(source, sourceName))
      setRenderedHtml(html)
      // Mount the export DOM only while generating the PDF.
      await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
      const node = exportRef.current
      if (!node) throw new Error('未找到 PDF 导出容器')
      const { jsPDF } = await import('jspdf')
      const html2canvas = (await import('html2canvas')).default
      const pdf = new jsPDF({ unit: 'mm', format: 'a4', orientation: 'portrait', compress: true })
      const hasCover = enhancedPdf
      if (hasCover) {
        const cover = createCoverImage({ title: effectiveTitle, subtitle, coverBg, coverTextColor, watermark })
        if (cover) pdf.addImage(cover, 'PNG', 0, 0, PDF_PAGE_WIDTH_MM, PDF_PAGE_HEIGHT_MM, undefined, 'FAST')
      }
      await document.fonts?.ready
      const bodyContent = node.querySelector<HTMLElement>('.mdpdf-body-content')
      if (!bodyContent) throw new Error('未找到 PDF 正文内容')
      paginatedDoc = createPaginatedDocument(bodyContent, node.parentElement || document.body)
      const bodyPages = Array.from(paginatedDoc.querySelectorAll<HTMLElement>('.mdpdf-body-page'))
      const captureScale = Math.min(Math.max(window.devicePixelRatio || 1.5, 1.5), 2)
      for (let index = 0; index < bodyPages.length; index += 1) {
        const page = bodyPages[index]
        const canvas = await html2canvas(page, {
          backgroundColor: '#ffffff',
          height: A4_HEIGHT_PX,
          scale: captureScale,
          scrollX: 0,
          scrollY: 0,
          useCORS: true,
          width: A4_WIDTH_PX,
          windowHeight: A4_HEIGHT_PX,
          windowWidth: A4_WIDTH_PX,
          x: 0,
          y: 0,
        })
        try {
          if (hasCover || index > 0) pdf.addPage()
          const image = canvas.toDataURL('image/jpeg', 0.94)
          pdf.addImage(image, 'JPEG', 0, 0, PDF_PAGE_WIDTH_MM, PDF_PAGE_HEIGHT_MM, undefined, 'FAST')
        } finally {
          canvas.width = 0
          canvas.height = 0
          page.remove()
        }
      }
      pdf.setProperties({ title: effectiveTitle, subject: subtitle, creator: '文档互转' })
      if (enhancedPdf && watermark.enabled) {
        const startPage = hasCover ? 2 : 1
        const pageCount = pdf.getNumberOfPages()
        const mark = createWatermarkImage({ ...watermark, color: '#1f2328' })
        if (mark) {
          for (let page = startPage; page <= pageCount; page += 1) {
            pdf.setPage(page)
            pdf.addImage(mark, 'PNG', 0, 0, PDF_PAGE_WIDTH_MM, PDF_PAGE_HEIGHT_MM, undefined, 'FAST')
          }
        }
      }
      if (isTauri()) {
        const { invoke } = await import('@tauri-apps/api/core')
        const bytes = new Uint8Array(pdf.output('arraybuffer'))
        const encodedPath = btoa(Array.from(new TextEncoder().encode(finalOutputPath), byte => String.fromCharCode(byte)).join(''))
        await invoke('write_document_pdf', bytes, { headers: { 'x-dbterm-output-path': encodedPath } })
        setLastOutputPath(finalOutputPath)
        toast.success(`PDF 已保存：${finalOutputPath}`)
      } else {
        pdf.save(finalOutputPath)
        setLastOutputPath(finalOutputPath)
        toast.success(`PDF 已生成：${finalOutputPath}`)
      }
    } catch (error) {
      toast.error(`导出失败：${String(error)}`)
    } finally {
      paginatedDoc?.remove()
      setRenderedHtml('')
      setBusy(false)
    }
  }

  const convertFile = async () => {
    const finalOutputPath = outputPath || await chooseOutputPath()
    if (!finalOutputPath) return
    if (canUseTextPdf) {
      await exportStyledPdf(finalOutputPath)
      return
    }
    if (!inputPath) {
      toast.error('请先选择源文件')
      return
    }
    if (!isTauri()) {
      toast.error('文件互转需要在桌面应用中使用')
      return
    }
    const { invoke } = await import('@tauri-apps/api/core')
    try {
      const probe = await invoke<ConverterProbe>('document_converter_probe', { inputFormat: inputExt, outputFormat: targetFormat })
      if (!probe.available) {
        setConverterModalOpen(true)
        return
      }
    } catch {
      setConverterModalOpen(true)
      return
    }
    setBusy(true)
    try {
      const result = await invoke<ConvertResult>('convert_document_file', {
        inputPath,
        outputPath: finalOutputPath,
        outputFormat: targetFormat,
      })
      setLastOutputPath(result.path)
      toast.success(`转换完成：${result.path}`)
    } catch (error) {
      toast.error(`转换失败：${String(error)}`)
    } finally {
      setBusy(false)
    }
  }

  const installConverters = async () => {
    if (!isTauri()) {
      toast.error('组件安装需要在桌面应用中使用')
      return
    }
    setConverterInstalling(true)
    setConverterInstallProgress({
      component: '文档转换组件',
      stage: '准备安装',
      downloaded: 0,
      total: 0,
      done: false,
      error: null,
    })
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      const probe = await invoke<ConverterProbe>('install_document_converter_components')
      if (probe.available) {
        setConverterModalOpen(false)
        toast.success('文档转换组件已安装')
      } else {
        toast.error(probe.message)
      }
    } catch (error) {
      toast.error(`组件安装失败：${String(error)}`)
    } finally {
      setConverterInstalling(false)
    }
  }

  return (
    <div className="docconvert-tool">
      <input ref={fileInputRef} className="mdpdf-file-input" type="file" accept=".pdf,.doc,.docx,.xls,.xlsx,.ppt,.pptx,.txt,.csv,.html,.htm,.rtf,.odt,.ods,.odp,.md,.markdown,text/markdown,text/plain" onChange={onFileInput} />
      <div className="tool-shell docconvert-shell">
        <header className="docflow-intro">
          <p>选择文件，自动匹配可用格式。转换在本机完成。</p>
          {isTauri() && <button className="docflow-link" onClick={() => setConverterModalOpen(true)} disabled={busy}><Settings2 size={14} />转换组件</button>}
        </header>
        {!hasSelectedSource ? (
          <section className="docflow-empty">
            <button className="docflow-picker" onClick={pickConvertFile}>
              <span className="docflow-picker__icon"><FileInput size={28} strokeWidth={1.5} /></span>
              <strong>选择要转换的文件</strong>
              <span>支持 Office、PDF、Markdown 和常用文本文档</span>
              <span className="docflow-picker__action"><FolderOpen size={15} />选择文件</span>
            </button>
            <div className="docflow-support">
              <h3>文档转 PDF</h3>
              <div><span>Word · Excel · PowerPoint</span><ArrowRight size={14} /><strong>PDF</strong></div>
              <small>DOC / DOCX · XLS / XLSX · PPT / PPTX · ODT / ODS / ODP</small>
              <div><span>Markdown · TXT</span><ArrowRight size={14} /><strong>PDF</strong></div>
              <small>支持编辑正文、设置封面与水印</small>
              <div><span>CSV · HTML · RTF</span><ArrowRight size={14} /><strong>PDF</strong></div>
              <h3 className="docflow-support__reverse">PDF 转其他格式</h3>
              <div><span>PDF</span><ArrowRight size={14} /><strong>Word / TXT</strong></div>
              <small>仅支持转 Word 或 TXT，不支持转 Excel / PPT；TXT 不含 OCR</small>

            </div>
            <div className="docflow-footnote">
              <span>Office / PDF 转换使用本地 LibreOffice / Poppler 组件，按需安装。</span>
              {hasDraft && <button className="docflow-link" onClick={() => setStyledSource(localStorage.getItem('tool-mdpdf-draft') || '', '未保存草稿.md')}>恢复 Markdown 草稿</button>}
            </div>
          </section>
        ) : (
          <section className="docconvert-workbench docflow-workbench">
            <div className="docflow-source">
              <span className="docflow-step">1</span>
              <span className="docflow-source__icon"><FileInput size={23} /></span>
              <div className="docflow-source__name"><strong>{sourceDisplayName}</strong><span title={sourceDisplayPath}>{sourceDisplayPath}</span></div>
              <span className="docflow-filetype">{sourceFormatLabel}</span>
              <button className="docconvert-path-btn" onClick={pickConvertFile} disabled={busy}>更换文件</button>
            </div>
            <div className="docflow-section">
              <div className="docflow-section__heading"><span className="docflow-step">2</span><h3>转换为</h3></div>
              <div className="docconvert-targets docflow-targets">
                {targetOptions.map(ext => (
                  <button key={ext} className={targetFormat === ext ? 'active' : ''} onClick={() => setTargetFormat(ext)} disabled={busy} aria-pressed={targetFormat === ext}>
                    {targetIcon(ext)}<span>{formatLabel(ext)}</span>{targetFormat === ext && <Check size={14} />}
                  </button>
                ))}
              </div>
              <p className="docflow-format-note">{inputExt === 'pdf'
                ? targetFormat === 'docx' ? '适合继续编辑文档；复杂表格、字体与分页的版式可能变化。' : '提取 PDF 中可选中的文字；扫描图片不含 OCR 识别。'
                : canUseTextPdf ? '保留 Markdown 排版，可编辑正文并设置封面、水印。' : '由本地转换组件生成 PDF，保留原文档的页面排版。'}</p>
            </div>
            {canUseTextPdf && (
              <div className="docflow-text-workspace">
                <div className="docconvert-text-editor">
                    <div className="docconvert-text-editor__head">
                      <span>Markdown / TXT 内容</span>
                      <button onClick={() => exportStyledPdf()} disabled={busy || !source.trim()}><Save size={13} />导出当前内容</button>
                    </div>
                    <textarea
                      className="tool-textarea"
                      value={source}
                      placeholder="选择 Markdown / TXT 文件后可在这里调整内容..."
                      spellCheck={false}
                      disabled={busy}
                      onChange={(event) => {
                        const value = event.target.value
                        setSource(value)
                        localStorage.setItem('tool-mdpdf-draft', value)
                      }}
                    />
                  </div>
                <details className="docflow-advanced">
                  <summary><Settings2 size={14} /><span>PDF 高级选项</span><small>封面 · 水印</small><ChevronDown size={14} /></summary>
                  <div className="docflow-advanced__body">
                    <label className="docconvert-switch"><input type="checkbox" checked={enhancedPdf} onChange={event => setEnhancedPdf(event.target.checked)} disabled={busy} />启用封面与水印</label>
                    {enhancedPdf && (<div className="docconvert-settings-grid">
                    <label className="tool-field">
                      <span>首页标题</span>
                      <input className="tool-input" value={title} onChange={event => setTitle(event.target.value)} placeholder="默认使用第一个一级标题" />
                    </label>
                    <label className="tool-field">
                      <span>副标题</span>
                      <input className="tool-input" value={subtitle} onChange={event => setSubtitle(event.target.value)} />
                    </label>
                    <label className="tool-field">
                      <span>首页背景色</span>
                      <input className="tool-input mdpdf-color-input" type="color" value={coverBg} onChange={event => setCoverBg(event.target.value)} />
                    </label>
                    <label className="tool-field">
                      <span>首页文字色</span>
                      <input className="tool-input mdpdf-color-input" type="color" value={coverTextColor} onChange={event => setCoverTextColor(event.target.value)} />
                    </label>
                    <label className="tool-check docconvert-check">
                      <input type="checkbox" checked={watermarkEnabled} onChange={event => setWatermarkEnabled(event.target.checked)} />
                      水印
                    </label>
                    <label className="tool-field">
                      <span>水印文字</span>
                      <input className="tool-input" value={watermarkText} onChange={event => setWatermarkText(event.target.value)} disabled={!watermarkEnabled} />
                    </label>
                    <label className="tool-field">
                      <span>列数</span>
                      <input className="tool-input" type="number" min={1} max={5} step={1} value={watermarkColumns} onChange={event => setWatermarkColumns(Number(event.target.value) || 2)} disabled={!watermarkEnabled} />
                    </label>
                    <label className="tool-field">
                      <span>行数</span>
                      <input className="tool-input" type="number" min={1} max={8} step={1} value={watermarkRows} onChange={event => setWatermarkRows(Number(event.target.value) || 5)} disabled={!watermarkEnabled} />
                    </label>
                    <label className="tool-field">
                      <span>角度</span>
                      <input className="tool-input" type="number" min={-60} max={60} step={1} value={watermarkAngle} onChange={event => setWatermarkAngle(Number(event.target.value) || 0)} disabled={!watermarkEnabled} />
                    </label>
                    <label className="tool-field">
                      <span>透明度</span>
                      <input className="tool-input" type="number" min={0.01} max={0.25} step={0.01} value={watermarkOpacity} onChange={event => setWatermarkOpacity(Number(event.target.value) || 0.06)} disabled={!watermarkEnabled} />
                    </label>
                  </div>)}
                  </div>
                </details>
              </div>
            )}
            <div className="docflow-section docflow-save">
              <div className="docflow-section__heading"><span className="docflow-step">3</span><h3>保存与转换</h3></div>
              <div className="docflow-save__row">
                <button className="docflow-save__path" onClick={chooseOutputPath} disabled={busy} title={outputDisplayPath}><Save size={15} /><span>{outputPath || '选择保存位置与文件名'}</span><FolderOpen size={15} /></button>
                <button className="docconvert-run-btn" onClick={convertFile} disabled={busy || !hasSelectedSource}>{busy ? <Loader2 size={16} className="spin" /> : <FileDown size={16} />}{busy ? '正在转换…' : '开始转换'}</button>
              </div>
              {!outputPath && <p className="docflow-format-note">也可直接开始转换，随后选择保存位置。</p>}
              {lastOutputPath && <div className="docflow-complete"><Check size={15} /><span title={lastOutputPath}>已保存：{baseName(lastOutputPath)}</span>{isTauri() && <button className="docflow-link" onClick={openOutputFolder}>在文件夹中显示</button>}</div>}
            </div>
          </section>
        )}
      </div>
      {busy && canUseTextPdf && renderedHtml && <div className="mdpdf-export-host" aria-hidden="true"><div ref={exportRef}><DocumentView html={renderedHtml} /></div></div>}
      {converterModalOpen && (
        <ConverterMissingModal
          installing={converterInstalling}
          progress={converterInstallProgress}
          onClose={() => setConverterModalOpen(false)}
          onInstall={installConverters}
          onRetry={async () => {
            try {
              const { invoke } = await import('@tauri-apps/api/core')
              const probe = await invoke<ConverterProbe>('document_converter_probe')
              if (probe.available) {
                setConverterModalOpen(false)
                toast.success('文档转换组件已就绪')
              } else {
                toast.error(probe.message)
              }
            } catch (error) {
              toast.error(`检测失败：${String(error)}`)
            }
          }}
        />
      )}
    </div>
  )
}
