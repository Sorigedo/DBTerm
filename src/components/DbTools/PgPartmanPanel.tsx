// PG6.3 — pg_partman 自动分区维护
import { useState, useEffect } from 'react'
import { createPortal } from 'react-dom'
import { X, Layers, RefreshCw, AlertTriangle, Copy, CheckCircle } from 'lucide-react'
import type { ConnType } from '../../types'
import { selectPgDbaToolStrategy } from './pgDbaToolStrategies'

interface Props {
  connType: ConnType
  connectionId: string
  schema?: string
  onClose: () => void
  onRunSql?: (sql: string) => void
  embedded?: boolean   // 嵌入 DBA 面板作为 tab 时为 true：去掉模态外壳，只渲染内容
}

interface PartmanConfig {
  parentTable: string
  controlColumn: string
  partitionType: string
  partitionInterval: string
  retention: string | null
  retentionKeepTable: boolean
  premake: number
  automaticMaintenance: string
  lastPartitionCreated: string
  lastRunTime: string
  totalPartitions: number
}

export default function PgPartmanPanel({ connectionId, connType, schema, onClose, onRunSql, embedded }: Props) {
  const strategy = selectPgDbaToolStrategy(connType)!
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [hasPartman, setHasPartman] = useState<boolean | null>(null)
  const [configs, setConfigs] = useState<PartmanConfig[]>([])
  const [selected, setSelected] = useState<string | null>(null)
  const [copied, setCopied] = useState('')
  const [running, setRunning] = useState(false)
  const [runMsg, setRunMsg] = useState('')

  useEffect(() => {
    if (embedded) return   // 嵌入时由 DBA 面板统一处理 Esc
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [onClose, embedded])

  const q = async (sql: string) => {
    const { invoke } = await import('@tauri-apps/api/core')
    type R = { columns: string[]; rows: (string | null)[][] }
    return invoke<R>('execute_query', { id: connectionId, sql })
  }

  const load = async () => {
    setLoading(true); setError('')
    try {
      // 检测 pg_partman 是否已安装
      const extRes = await q(strategy.panels.partman.query('extension'))
      const installed = strategy.panels.partman.isInstalled(extRes.rows)
      setHasPartman(installed)
      if (!installed) { setLoading(false); return }

      // 读取 partman.part_config
      const res = await q(strategy.panels.partman.query('config', schema ?? ''))
      const cfgList: PartmanConfig[] = await strategy.panels.partman.mapConfigRows(res.rows, async parentTable => {
        const count = await q(strategy.panels.partman.query('count', parentTable))
        return strategy.panels.partman.mapPartitionCount(count.rows)
      })
      setConfigs(cfgList)
      if (cfgList.length > 0 && !selected) setSelected(cfgList[0].parentTable)
    } catch (e) { setError(String(e)) } finally { setLoading(false) }
  }

  useEffect(() => { load() }, [])

  const cur = configs.find(c => c.parentTable === selected) ?? null

  const copyCmd = (cmd: string) => {
    navigator.clipboard.writeText(cmd)
    setCopied(cmd)
    setTimeout(() => setCopied(''), 1500)
  }

  const runMaintenance = async (table: string) => {
    if (!window.confirm(`确认手动触发 ${table} 的 pg_partman 维护（创建新分区 + 清理过期分区）？`)) return
    setRunning(true); setRunMsg(''); setError('')
    try {
      await q(strategy.panels.partman.maintenance(table))
      setRunMsg(`✓ ${table} 维护完成`)
      await load()
    } catch (e) { setError(String(e)) } finally { setRunning(false) }
  }

  const fmtTime = (s: string) => (!s || s === 'null' || s === '') ? '—' : (() => { try { return new Date(s).toLocaleString() } catch { return s } })()

  const nativePartmanScript = strategy.panels.partman.nativeScript

  const inner = (
    <>
        {/* 嵌入模式：因无标题栏，单独提供一行内联紧凑刷新 */}
        {embedded && (
          <div style={{ display: 'flex', alignItems: 'center', padding: '6px 12px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
            <span style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-bright)' }}>pg_partman 自动分区维护</span>
            <button onClick={load} disabled={loading} style={{ marginLeft: 'auto', color: 'var(--text-muted)', lineHeight: 0, padding: 4, background: 'transparent', cursor: 'pointer' }}>
              <RefreshCw size={13} className={loading ? 'spin' : ''} />
            </button>
          </div>
        )}

        {runMsg && <div style={{ padding: '8px 16px', background: 'rgba(22,163,74,0.08)', color: 'var(--success)', fontSize: 12, flexShrink: 0 }}>{runMsg}</div>}
        {error && <div style={{ padding: '8px 16px', background: 'rgba(220,38,38,0.08)', color: 'var(--error)', fontSize: 12, flexShrink: 0 }}>{error}</div>}

        {loading ? (
          <div style={{ flex: 1, display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--text-muted)', fontSize: 12 }}>加载中…</div>
        ) : hasPartman === false ? (
          <div style={{ flex: 1, padding: 24, display: 'flex', flexDirection: 'column', gap: 16, overflow: 'auto' }}>
            <div style={{ display: 'flex', gap: 8, padding: '12px 14px', background: 'rgba(234,88,12,0.07)', border: '1px solid rgba(234,88,12,0.2)', borderRadius: 8 }}>
              <AlertTriangle size={14} color="var(--warning)" style={{ flexShrink: 0, marginTop: 1 }} />
              <div style={{ fontSize: 12, color: 'var(--warning)', lineHeight: 1.7 }}>
                <b>pg_partman 扩展未安装。</b><br />
                安装：<code style={{ background: 'rgba(0,0,0,0.1)', borderRadius: 3, padding: '1px 5px' }}>apt install postgresql-14-partman</code>，然后在数据库内：<br />
                <code style={{ background: 'rgba(0,0,0,0.1)', borderRadius: 3, padding: '1px 5px' }}>{strategy.panels.partman.installSql}</code>
              </div>
            </div>

            <div style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-bright)', marginBottom: 4 }}>无 pg_partman 的原生分区滚动维护脚本</div>
            <div style={{ fontSize: 11.5, color: 'var(--text-muted)', lineHeight: 1.7 }}>
              如果不安装 pg_partman，可以用以下方式手动管理滚动分区：
            </div>
            {(() => {
              const script = nativePartmanScript('your_schema.your_table', 'monthly', 'created_at')
              return (
                <div style={{ background: 'var(--surface-2)', borderRadius: 8, overflow: 'hidden', border: '1px solid var(--border)' }}>
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', padding: '6px 10px', borderBottom: '1px solid var(--border)' }}>
                    <span style={{ fontSize: 11, color: 'var(--text-muted)' }}>原生滚动分区示例（修改后保存为 cron 任务）</span>
                    <button onClick={() => { copyCmd(script); onRunSql?.(script) }}
                      style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 11, color: copied === script ? '#16a34a' : 'var(--text-muted)', padding: '3px 8px', borderRadius: 5, background: 'var(--surface)', border: '1px solid var(--border)' }}>
                      {copied === script ? <CheckCircle size={11} /> : <Copy size={11} />}
                      发送到编辑器
                    </button>
                  </div>
                  <pre style={{ margin: 0, padding: '10px 12px', fontSize: 11.5, fontFamily: 'var(--font-mono)', color: 'var(--text)', whiteSpace: 'pre-wrap', wordBreak: 'break-all', maxHeight: 300, overflow: 'auto' }}>{script}</pre>
                </div>
              )
            })()}
          </div>
        ) : configs.length === 0 ? (
          <div style={{ flex: 1, display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center', gap: 8, color: 'var(--text-muted)', fontSize: 12 }}>
            <Layers size={32} color="var(--border)" />
            <div>pg_partman 已安装，但 partman.part_config 中无配置项</div>
            <div style={{ fontSize: 11, color: 'var(--text-muted)' }}>需先用 partman.create_parent() 初始化分区表</div>
          </div>
        ) : (
          <div style={{ flex: 1, overflow: 'hidden', display: 'flex' }}>
            {/* 左侧表列表 */}
            <div style={{ width: 220, borderRight: '1px solid var(--border)', overflow: 'auto', flexShrink: 0, padding: '8px 0' }}>
              {configs.map(c => (
                <div
                  key={c.parentTable}
                  onClick={() => { setSelected(c.parentTable); setRunMsg('') }}
                  style={{
                    padding: '8px 14px', cursor: 'pointer',
                    background: selected === c.parentTable ? 'var(--accent-bg)' : 'transparent',
                    borderLeft: selected === c.parentTable ? '2px solid var(--accent)' : '2px solid transparent',
                  }}
                >
                  <div style={{ fontSize: 12, fontWeight: 600, color: selected === c.parentTable ? 'var(--accent)' : 'var(--text-bright)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{c.parentTable}</div>
                  <div style={{ fontSize: 10, color: 'var(--text-muted)' }}>
                    {c.partitionType} · {c.partitionInterval} · {c.totalPartitions} 个分区
                  </div>
                  {c.automaticMaintenance !== 'on' && (
                    <div style={{ fontSize: 10, color: 'var(--warning)', marginTop: 2 }}>⚠ 自动维护已关闭</div>
                  )}
                </div>
              ))}
            </div>

            {/* 右侧详情 */}
            {cur && (
              <div style={{ flex: 1, overflow: 'auto', padding: 16, display: 'flex', flexDirection: 'column', gap: 14 }}>
                {/* 基本配置 */}
                <div style={{ background: 'var(--surface-2)', borderRadius: 8, padding: 14, display: 'flex', flexDirection: 'column', gap: 8 }}>
                  <div style={{ fontSize: 12, fontWeight: 600, color: 'var(--text-bright)', marginBottom: 4 }}>{cur.parentTable}</div>
                  <div style={{ display: 'grid', gridTemplateColumns: 'repeat(2, max-content 1fr)', gap: '6px 20px', fontSize: 12 }}>
                    {[
                      ['分区列', cur.controlColumn],
                      ['分区类型', cur.partitionType],
                      ['分区间隔', cur.partitionInterval],
                      ['预创建数', String(cur.premake)],
                      ['自动维护', cur.automaticMaintenance],
                      ['分区总数', String(cur.totalPartitions)],
                      ['上次维护', fmtTime(cur.lastRunTime)],
                    ].map(([k, v]) => (
                      <><span key={`k-${k}`} style={{ color: 'var(--text-muted)', whiteSpace: 'nowrap' }}>{k}</span>
                      <span key={`v-${k}`} style={{ fontFamily: 'var(--font-mono)', color: 'var(--text)', wordBreak: 'break-all' }}>{v}</span></>
                    ))}
                  </div>
                  {cur.retention && (
                    <div style={{ fontSize: 12, marginTop: 4 }}>
                      <span style={{ color: 'var(--text-muted)' }}>保留策略：</span>
                      <span style={{ fontFamily: 'var(--font-mono)', color: cur.retentionKeepTable ? '#ea580c' : '#dc2626' }}>
                        {cur.retention}（{cur.retentionKeepTable ? '保留表结构' : '删除旧分区'}）
                      </span>
                    </div>
                  )}
                </div>

                {/* 告警 */}
                {cur.automaticMaintenance !== 'on' && (
                  <div style={{ display: 'flex', gap: 8, padding: '10px 12px', background: 'rgba(234,88,12,0.07)', border: '1px solid rgba(234,88,12,0.2)', borderRadius: 8 }}>
                    <AlertTriangle size={13} color="var(--warning)" style={{ flexShrink: 0, marginTop: 1 }} />
                    <div style={{ fontSize: 12, color: 'var(--warning)' }}>此表的自动维护已关闭（automatic_maintenance=off），新分区不会被自动创建。</div>
                  </div>
                )}

                {/* 操作按钮 */}
                <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                  <button
                    onClick={() => runMaintenance(cur.parentTable)}
                    disabled={running}
                    style={{ padding: '7px 14px', borderRadius: 7, fontSize: 12, fontWeight: 600, background: 'var(--accent)', color: '#fff', opacity: running ? 0.6 : 1 }}
                  >
                    {running ? '维护中…' : '手动触发维护'}
                  </button>
                  <button
                    onClick={() => {
                      const sql = strategy.panels.partman.query('maintenanceProc')
                      copyCmd(sql)
                      onRunSql?.(sql)
                    }}
                    style={{ padding: '7px 14px', borderRadius: 7, fontSize: 12, background: 'var(--surface-2)', border: '1px solid var(--border)', color: 'var(--text)', display: 'flex', alignItems: 'center', gap: 5 }}
                  >
                    <Copy size={11} /> run_maintenance_proc()
                  </button>
                </div>

                {/* 维护命令说明 */}
                <div style={{ background: 'var(--surface-2)', borderRadius: 8, padding: 12, fontSize: 11.5, color: 'var(--text-muted)', lineHeight: 1.7 }}>
                  <b>自动维护建议：</b>在 pg_cron 或操作系统 cron 中定期执行：<br />
                  <code style={{ background: 'var(--surface)', borderRadius: 3, padding: '1px 6px', display: 'inline-block', marginTop: 4 }}>
                    {strategy.panels.partman.query('maintenanceProc')}
                  </code><br />
                  <span style={{ fontSize: 11, marginTop: 4, display: 'block' }}>
                    pg_partman 会根据 premake 值提前创建分区，并按 retention 策略自动删除或解附旧分区。
                  </span>
                </div>
              </div>
            )}
          </div>
        )}
    </>
  )

  // 嵌入 DBA 面板：只渲染内容，无模态外壳（刷新已并入子tab行）
  if (embedded) {
    return (
      <div style={{ display: 'flex', flexDirection: 'column', height: '100%', overflow: 'hidden' }}>
        {inner}
      </div>
    )
  }

  return createPortal(
    <div className="cdlg-overlay" onMouseDown={onClose}>
      <div
        className="cdlg-box"
        onMouseDown={e => e.stopPropagation()}
        style={{ width: 860, maxHeight: '90vh', display: 'flex', flexDirection: 'column', borderRadius: 14, overflow: 'hidden' }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '12px 16px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
          <Layers size={14} color="var(--accent)" />
          <span style={{ fontWeight: 600, fontSize: 13, color: 'var(--text-bright)' }}>pg_partman 自动分区维护</span>
          <div style={{ marginLeft: 'auto', display: 'flex', gap: 6 }}>
            <button onClick={load} style={{ color: 'var(--text-muted)', padding: 4, lineHeight: 0 }} disabled={loading}>
              <RefreshCw size={13} className={loading ? 'spin' : ''} />
            </button>
            <button onClick={onClose} style={{ color: 'var(--text-muted)', padding: 4, lineHeight: 0 }}><X size={13} /></button>
          </div>
        </div>
        {inner}
      </div>
    </div>,
    document.body
  )
}
