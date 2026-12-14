import { useState } from 'react'
import { createPortal } from 'react-dom'
import { X, BookOpen, Search, Play, Copy } from 'lucide-react'
import { DBA_TEMPLATES, selectDbaTemplatesStrategy, type DbaTemplate } from './dbaTemplatesStrategy'

interface Props {
  connType: string
  onRun: (sql: string) => void
  onClose: () => void
}



export default function DbaTemplatesPanel({ connType, onRun, onClose }: Props) {
  const [filter, setFilter] = useState('')
  const [cat, setCat] = useState<string | null>(null)
  const [copied, setCopied] = useState('')

  const databaseTags = selectDbaTemplatesStrategy(connType).databaseTags
  const dbFilter = (t: DbaTemplate) => databaseTags.includes(t.db)
  // 只展示当前库有效的分类 tab
  const visibleCategories = [...new Set(DBA_TEMPLATES.filter(dbFilter).map(t => t.category))]

  const q = filter.toLowerCase()
  const shown = DBA_TEMPLATES.filter(t =>
    dbFilter(t) &&
    (!cat || t.category === cat) &&
    (!q || t.name.toLowerCase().includes(q) || t.desc.toLowerCase().includes(q))
  )

  const copy = (sql: string) => {
    navigator.clipboard.writeText(sql)
    setCopied(sql)
    setTimeout(() => setCopied(''), 1500)
  }

  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div
        className="cdlg-box"
        onMouseDown={e => e.stopPropagation()}
        style={{ width: 720, maxHeight: '88vh', display: 'flex', flexDirection: 'column', borderRadius: 14, overflow: 'hidden' }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '14px 16px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
          <BookOpen size={15} color="var(--accent)" />
          <span style={{ fontWeight: 600, color: 'var(--text-bright)', fontSize: 14 }}>DBA 诊断模板库</span>
          <span style={{ fontSize: 11, color: 'var(--text-muted)', marginLeft: 2 }}>{shown.length} 个模板</span>
          <button onClick={onClose} style={{ marginLeft: 'auto', color: 'var(--text-muted)', lineHeight: 0 }}><X size={15} /></button>
        </div>

        {/* 搜索 + 分类 */}
        <div style={{ padding: '10px 16px', borderBottom: '1px solid var(--border)', flexShrink: 0, display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div style={{ position: 'relative' }}>
            <Search size={13} style={{ position: 'absolute', left: 9, top: '50%', transform: 'translateY(-50%)', color: 'var(--text-muted)', pointerEvents: 'none' }} />
            <input value={filter} onChange={e => setFilter(e.target.value)} placeholder="搜索模板…" style={{ width: '100%', padding: '6px 10px 6px 28px', fontSize: 12 }} />
          </div>
          <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
            <button
              onClick={() => setCat(null)}
              style={{ padding: '4px 10px', borderRadius: 6, fontSize: 11, fontWeight: !cat ? 600 : 400, background: !cat ? 'var(--accent)' : 'var(--surface-2)', color: !cat ? '#fff' : 'var(--text-muted)', border: '1px solid var(--border)' }}
            >全部</button>
            {visibleCategories.map(c => (
              <button
                key={c}
                onClick={() => setCat(cat === c ? null : c)}
                style={{ padding: '4px 10px', borderRadius: 6, fontSize: 11, fontWeight: cat === c ? 600 : 400, background: cat === c ? 'var(--accent)' : 'var(--surface-2)', color: cat === c ? '#fff' : 'var(--text-muted)', border: '1px solid var(--border)' }}
              >{c}</button>
            ))}
          </div>
        </div>

        {/* 模板列表 */}
        <div style={{ flex: 1, overflow: 'auto' }}>
          {shown.length === 0 ? (
            <div style={{ padding: 32, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>无匹配模板</div>
          ) : shown.map(t => (
            <div
              key={t.id}
              style={{ padding: '12px 16px', borderBottom: '1px solid var(--border-subtle)', display: 'flex', flexDirection: 'column', gap: 6 }}
            >
              <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <span style={{ fontSize: 10, color: 'var(--accent)', background: 'var(--accent-bg)', borderRadius: 4, padding: '1px 6px' }}>{t.category}</span>
                <span style={{ fontWeight: 600, color: 'var(--text-bright)', fontSize: 13, flex: 1 }}>{t.name}</span>
                <div style={{ display: 'flex', gap: 4 }}>
                  <button
                    onClick={() => copy(t.sql)}
                    style={{ color: copied === t.sql ? '#16a34a' : 'var(--text-muted)', lineHeight: 0, padding: 4 }}
                  ><Copy size={13} /></button>
                  <button
                    onClick={() => { onRun(t.sql); onClose() }}
                    style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 11, color: '#fff', padding: '3px 10px', borderRadius: 5, background: 'var(--accent)', fontWeight: 500 }}
                  >
                    <Play size={10} /> 执行
                  </button>
                </div>
              </div>
              <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>{t.desc}</div>
              <pre style={{
                fontFamily: 'var(--font-mono)', fontSize: 11, color: 'var(--text)', background: 'var(--surface-2)',
                borderRadius: 6, padding: '6px 10px', maxHeight: 80, overflow: 'auto',
                margin: 0, whiteSpace: 'pre-wrap', wordBreak: 'break-all',
              }}>{t.sql}</pre>
            </div>
          ))}
        </div>
      </div>
    </div>,
    document.body
  )
}
