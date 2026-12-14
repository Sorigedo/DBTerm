// SQL Server 专属工具（嵌入 DBA 面板的「专属工具▾」）：索引碎片整理 / SQL Agent 作业 / 等待统计 / 备份历史·AlwaysOn
// 统一走 execute_query 跑 DMV / msdb 系统视图，无需新增后端命令。
import { useState, useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { RefreshCw, Play } from 'lucide-react'
import { friendlyDbError } from '../../utils/dbError'
import { selectMssqlToolsStrategy } from './mssqlToolsStrategy'

interface Props {
  connectionId: string
  onClose: () => void
  embedded?: boolean
  onRunSql?: (sql: string) => void
}

interface QResult { columns: string[]; rows: (string | null)[][] }
const runQ = (id: string, sql: string) => invoke<QResult>('execute_query', { id, sql })

// ── 共享外壳：工具栏(标题 + 刷新) + 错误条 + 内容滚动区 ──
function Shell({ title, loading, error, onRefresh, children, footer }: {
  title: string; loading: boolean; error: string; onRefresh: () => void
  children: React.ReactNode; footer?: React.ReactNode
}) {
  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%', overflow: 'hidden' }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '6px 12px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
        <span style={{ fontSize: 12, color: 'var(--text-muted)' }}>{title}</span>
        <button onClick={onRefresh} style={{ marginLeft: 'auto', color: 'var(--text-muted)', lineHeight: 0, padding: 4, background: 'transparent', cursor: 'pointer' }}>
          <RefreshCw size={13} className={loading ? 'spin' : ''} />
        </button>
      </div>
      {error && <div style={{ padding: '8px 12px', fontSize: 12, color: 'var(--error)', background: 'var(--error-bg)', flexShrink: 0 }}>{error}</div>}
      <div style={{ flex: 1, overflow: 'auto' }}>
        {loading ? <div style={{ padding: 32, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>加载中…</div> : children}
      </div>
      {footer}
    </div>
  )
}

// ── 通用表格（带可选操作列）──
function Table({ cols, rows, action }: { cols: string[]; rows: (string | null)[][]; action?: (row: (string | null)[]) => React.ReactNode }) {
  if (rows.length === 0) return <div style={{ padding: 32, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>暂无数据</div>
  return (
    <table style={{ width: '100%', borderCollapse: 'collapse', fontSize: 12 }}>
      <thead style={{ background: 'var(--surface-2)', position: 'sticky', top: 0 }}>
        <tr>
          {cols.map((c, i) => <th key={i} style={{ padding: '6px 10px', textAlign: 'left', fontWeight: 600, color: 'var(--text-muted)', borderBottom: '1px solid var(--border)', whiteSpace: 'nowrap' }}>{c}</th>)}
          {action && <th style={{ padding: '6px 10px', color: 'var(--text-muted)', borderBottom: '1px solid var(--border)' }}>操作</th>}
        </tr>
      </thead>
      <tbody>
        {rows.map((row, ri) => (
          <tr key={ri} style={{ borderBottom: '1px solid var(--border-subtle)' }}>
            {row.map((cell, ci) => <td key={ci} style={{ padding: '5px 10px', color: 'var(--text)', fontFamily: 'var(--font-mono)', fontSize: 11, maxWidth: 320, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} data-tip={cell ?? ''}>{cell ?? <span style={{ color: 'var(--text-muted)' }}>NULL</span>}</td>)}
            {action && <td style={{ padding: '4px 10px', whiteSpace: 'nowrap' }}>{action(row)}</td>}
          </tr>
        ))}
      </tbody>
    </table>
  )
}

function useQuery(connectionId: string, sql: string) {
  const [res, setRes] = useState<QResult>({ columns: [], rows: [] })
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const load = async () => {
    setLoading(true); setError('')
    try { setRes(await runQ(connectionId, sql)) }
    catch (e) { setError(friendlyDbError(e)); setRes({ columns: [], rows: [] }) }
    finally { setLoading(false) }
  }
  useEffect(() => { load() }, [connectionId])
  return { res, loading, error, reload: load }
}

const idx = (cols: string[], name: string) => cols.indexOf(name)

// ── 1. 索引碎片整理 ──
export function MssqlIndexFragPanel({ connectionId, onRunSql }: Props) {
  const { res, loading, error, reload } = useQuery(connectionId, selectMssqlToolsStrategy('sqlServer')!.fragmentSql)
  const si = idx(res.columns, 'schema_name'), ti = idx(res.columns, 'table_name'), ii = idx(res.columns, 'index_name'), fi = idx(res.columns, 'frag_pct')
  return (
    <Shell title="碎片率 > 5% 且页数 > 100 的索引（建议 ≥30% REBUILD，否则 REORGANIZE）" loading={loading} error={error} onRefresh={reload}
      footer={<div style={{ padding: '6px 12px', borderTop: '1px solid var(--border)', fontSize: 11, color: 'var(--text-muted)', flexShrink: 0 }}>共 {res.rows.length} 个 · 点「整理」把语句发到编辑器执行</div>}>
      <Table cols={res.columns} rows={res.rows} action={(row) => {
        const frag = Number(row[fi] ?? 0)
        const maintenance = selectMssqlToolsStrategy('sqlServer')!.buildIndexMaintenanceSql(
          row[si], row[ti], row[ii], frag,
        )
        return <button onClick={() => onRunSql?.(maintenance.sql)}
          style={{ display: 'inline-flex', alignItems: 'center', gap: 4, padding: '2px 8px', borderRadius: 5, fontSize: 11, cursor: 'pointer', background: 'var(--accent-bg)', color: 'var(--accent)', border: '1px solid var(--border)' }}>
          <Play size={11} /> {maintenance.operation === 'REBUILD' ? '重建' : '整理'}
        </button>
      }} />
    </Shell>
  )
}

// ── 2. SQL Agent 作业 ──
export function MssqlAgentJobsPanel({ connectionId }: Props) {
  const { res, loading, error, reload } = useQuery(connectionId, selectMssqlToolsStrategy('sqlServer')!.agentJobsSql)
  return (
    <Shell title="SQL Server Agent 作业（msdb.sysjobs）" loading={loading} error={error} onRefresh={reload}
      footer={<div style={{ padding: '6px 12px', borderTop: '1px solid var(--border)', fontSize: 11, color: 'var(--text-muted)', flexShrink: 0 }}>共 {res.rows.length} 个作业</div>}>
      <Table cols={res.columns} rows={res.rows} />
    </Shell>
  )
}

// ── 3. 等待统计 ──
export function MssqlWaitStatsPanel({ connectionId }: Props) {
  const { res, loading, error, reload } = useQuery(connectionId, selectMssqlToolsStrategy('sqlServer')!.waitStatsSql)
  return (
    <Shell title="Top 30 等待事件（sys.dm_os_wait_stats，已过滤无害等待）" loading={loading} error={error} onRefresh={reload}
      footer={<div style={{ padding: '6px 12px', borderTop: '1px solid var(--border)', fontSize: 11, color: 'var(--text-muted)', flexShrink: 0 }}>wait_time_ms = 资源等待 + 信号等待；signal 高说明 CPU 压力</div>}>
      <Table cols={res.columns} rows={res.rows} />
    </Shell>
  )
}

// ── 4. 备份历史 / AlwaysOn ──
export function MssqlBackupPanel({ connectionId }: Props) {
  const [tab, setTab] = useState<'backup' | 'ag'>('backup')
  const strategy = selectMssqlToolsStrategy('sqlServer')!
  const backup = useQuery(connectionId, strategy.backupSql)
  const [agRes, setAgRes] = useState<QResult>({ columns: [], rows: [] })
  const [agLoading, setAgLoading] = useState(false)
  const [agError, setAgError] = useState('')
  const loadAg = async () => {
    setAgLoading(true); setAgError('')
    try { setAgRes(await runQ(connectionId, strategy.availabilityGroupsSql)) }
    catch (e) { setAgError(friendlyDbError(e)); setAgRes({ columns: [], rows: [] }) }
    finally { setAgLoading(false) }
  }
  useEffect(() => { if (tab === 'ag' && agRes.columns.length === 0 && !agError) loadAg() }, [tab])

  const cur = tab === 'backup' ? backup : { res: agRes, loading: agLoading, error: agError, reload: loadAg }
  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%', overflow: 'hidden' }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 4, padding: '6px 12px', borderBottom: '1px solid var(--border)', flexShrink: 0 }}>
        {(['backup', 'ag'] as const).map(k => (
          <button key={k} onClick={() => setTab(k)}
            style={{ padding: '4px 12px', borderRadius: 6, fontSize: 12, fontWeight: tab === k ? 600 : 400, cursor: 'pointer',
              background: tab === k ? 'var(--accent)' : 'var(--surface-2)', color: tab === k ? '#fff' : 'var(--text-muted)', border: '1px solid var(--border)' }}>
            {k === 'backup' ? '备份历史' : 'AlwaysOn 可用性组'}
          </button>
        ))}
        <button onClick={cur.reload} style={{ marginLeft: 'auto', color: 'var(--text-muted)', lineHeight: 0, padding: 4, background: 'transparent', cursor: 'pointer' }}>
          <RefreshCw size={13} className={cur.loading ? 'spin' : ''} />
        </button>
      </div>
      {cur.error && <div style={{ padding: '8px 12px', fontSize: 12, color: 'var(--error)', background: 'var(--error-bg)', flexShrink: 0 }}>{cur.error}</div>}
      <div style={{ flex: 1, overflow: 'auto' }}>
        {cur.loading ? <div style={{ padding: 32, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>加载中…</div>
          : tab === 'ag' && cur.res.rows.length === 0 && !cur.error
            ? <div style={{ padding: 32, textAlign: 'center', color: 'var(--text-muted)', fontSize: 12 }}>未配置 AlwaysOn 可用性组</div>
            : <Table cols={cur.res.columns} rows={cur.res.rows} />}
      </div>
    </div>
  )
}
