import { useState, useEffect } from 'react'
import { createPortal } from 'react-dom'
import { X, Stethoscope, CheckCircle, AlertTriangle, XCircle, RefreshCw, Download } from 'lucide-react'
import { toast } from '../../stores/toastStore'
import { queueLocalTextExport } from '../../utils/exportTasks'
import { selectHealthCheckStrategies, type HealthItem } from './healthCheckStrategy'

// Tauri WebView2 不支持浏览器 blob 下载，统一走保存对话框 + 后端写文件
async function saveTextFile(content: string, defaultName: string, label: string, ext: string) {
  try {
    const { save } = await import('@tauri-apps/plugin-dialog')
    const path = await save({ defaultPath: defaultName, filters: [{ name: label, extensions: [ext] }] })
    if (!path) return
    queueLocalTextExport(path, content, label)
  } catch (e) {
    toast.error(`导出失败：${String(e)}`)
  }
}

interface Props {
  connectionId: string
  schema: string
  connType?: string
  onClose: () => void
}

const STATUS_ICON = {
  ok:    <CheckCircle size={14} color="var(--success)" />,
  warn:  <AlertTriangle size={14} color="var(--warning)" />,
  error: <XCircle size={14} color="var(--error)" />,
}

const STATUS_COLOR = {
  ok:    '#16a34a',
  warn:  '#ea580c',
  error: '#dc2626',
}

const STATUS_BG = {
  ok:    'rgba(22,163,74,0.06)',
  warn:  'rgba(234,88,12,0.07)',
  error: 'rgba(220,38,38,0.07)',
}

const STATUS_LABEL = { ok: '正常', warn: '警告', error: '异常' }

export default function HealthCheckPanel({ connectionId, schema, connType, onClose }: Props) {
  const [items, setItems] = useState<HealthItem[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')

  const run = async () => {
    setLoading(true)
    setError('')
    setItems([])
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      const list = await invoke<HealthItem[]>('db_health_check', { id: connectionId, schema })
      const extra: HealthItem[] = []
      for (const strategy of selectHealthCheckStrategies(connType)) {
        extra.push(...await strategy.run({
          connectionId,
          schema,
          query: sql => invoke<{ columns: string[]; rows: (string | null)[][] }>('execute_query', { id: connectionId, sql }),
        }))
      }
      setItems([...list, ...extra])
    } catch (e) {
      setError(String(e))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => { run() }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [onClose])

  const score = items.length === 0 ? 100
    : Math.round((items.filter(i => i.status === 'ok').length / items.length) * 100)

  const scoreColor = score >= 90 ? '#16a34a' : score >= 70 ? '#ea580c' : '#dc2626'

  const categories = [...new Set(items.map(i => i.category))]

  const exportReport = async () => {
    const lines = ['# 健康巡检报告', `时间: ${new Date().toLocaleString()}`, `综合评分: ${score}分`, '']
    for (const cat of categories) {
      lines.push(`## ${cat}`)
      for (const item of items.filter(i => i.category === cat)) {
        lines.push(`### [${STATUS_LABEL[item.status]}] ${item.name}`)
        lines.push(`详情: ${item.detail}`)
        if (item.status !== 'ok') lines.push(`建议: ${item.suggestion}`)
        lines.push('')
      }
    }
    await saveTextFile(lines.join('\n'), `health_check_${Date.now()}.md`, 'Markdown 文件', 'md')
  }

  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div
        className="cdlg-box"
        onMouseDown={e => e.stopPropagation()}
        style={{ width: 720, maxHeight: '88vh', display: 'flex', flexDirection: 'column', borderRadius: 14, overflow: 'hidden' }}
      >
        {/* Header */}
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '14px 16px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
          <Stethoscope size={15} color="var(--accent)" />
          <span style={{ fontWeight: 600, color: 'var(--text-bright)', fontSize: 14 }}>健康巡检</span>
          {schema && <span style={{ fontSize: 11, color: 'var(--text-muted)', fontFamily: 'var(--font-mono)' }}>· {schema}</span>}
          <div style={{ marginLeft: 'auto', display: 'flex', alignItems: 'center', gap: 8 }}>
            {!loading && items.length > 0 && (
              <button onClick={exportReport} style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 11, color: 'var(--text-muted)', padding: '3px 8px', borderRadius: 5, border: '1px solid var(--border)', background: 'var(--surface)' }}>
                <Download size={11} /> 导出
              </button>
            )}
            <button onClick={run} style={{ color: 'var(--text-muted)', lineHeight: 0, padding: 4 }}><RefreshCw size={14} /></button>
            <button onClick={onClose} style={{ color: 'var(--text-muted)', lineHeight: 0 }}><X size={15} /></button>
          </div>
        </div>

        {error && (
          <div style={{ padding: '8px 16px', fontSize: 12, color: 'var(--error)', flexShrink: 0 }}>{error}</div>
        )}

        <div style={{ flex: 1, overflow: 'auto' }}>
          {loading ? (
            <div style={{ padding: 40, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>巡检中，请稍候…</div>
          ) : items.length === 0 && !error ? (
            <div style={{ padding: 40, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>无巡检结果</div>
          ) : (
            <>
              {/* Score card */}
              <div style={{ display: 'flex', alignItems: 'center', gap: 20, padding: '16px 20px', borderBottom: '1px solid var(--border)', background: 'var(--surface-2)' }}>
                <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'center', minWidth: 80 }}>
                  <span style={{ fontSize: 36, fontWeight: 700, color: scoreColor, lineHeight: 1 }}>{score}</span>
                  <span style={{ fontSize: 11, color: 'var(--text-muted)', marginTop: 2 }}>综合评分</span>
                </div>
                <div style={{ display: 'flex', gap: 16 }}>
                  {(['ok', 'warn', 'error'] as const).map(s => (
                    <div key={s} style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                      {STATUS_ICON[s]}
                      <span style={{ fontSize: 13, fontWeight: 600, color: STATUS_COLOR[s] }}>
                        {items.filter(i => i.status === s).length}
                      </span>
                      <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>{STATUS_LABEL[s]}</span>
                    </div>
                  ))}
                </div>
              </div>

              {/* Items by category */}
              {categories.map(cat => (
                <div key={cat}>
                  <div style={{ padding: '8px 16px', fontSize: 11, fontWeight: 600, color: 'var(--text-muted)', background: 'var(--surface-2)', borderBottom: '1px solid var(--border-subtle)', textTransform: 'uppercase', letterSpacing: '0.05em' }}>
                    {cat}
                  </div>
                  {items.filter(i => i.category === cat).map((item, idx) => (
                    <div
                      key={idx}
                      style={{ padding: '12px 16px', borderBottom: '1px solid var(--border-subtle)', background: STATUS_BG[item.status] }}
                    >
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginBottom: 5 }}>
                        {STATUS_ICON[item.status]}
                        <span style={{ fontWeight: 600, fontSize: 13, color: 'var(--text-bright)' }}>{item.name}</span>
                        <span style={{ fontSize: 11, color: STATUS_COLOR[item.status], background: `${STATUS_BG[item.status]}`, borderRadius: 4, padding: '1px 6px', border: `1px solid ${STATUS_COLOR[item.status]}33` }}>
                          {STATUS_LABEL[item.status]}
                        </span>
                      </div>
                      <div style={{ fontSize: 12, color: 'var(--text)', marginBottom: item.status !== 'ok' ? 4 : 0 }}>
                        {item.detail}
                      </div>
                      {item.status !== 'ok' && (
                        <div style={{ fontSize: 11, color: 'var(--text-muted)', display: 'flex', gap: 4 }}>
                          <span style={{ color: 'var(--accent)' }}>建议：</span>
                          {item.suggestion}
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              ))}
            </>
          )}
        </div>
      </div>
    </div>,
    document.body
  )
}
