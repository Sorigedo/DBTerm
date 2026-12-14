import type { ConnType } from '../../types'

interface PgPitrGuideStrategy {
  connType: ConnType | string
  supported: boolean
  snippets: {
    restoreBase: string
    restoreConfig: string
    promote: string
    delayedStandby: string
    dirtyRead: string
  }
}

const POSTGRES_SNIPPETS = {
  restoreBase: `# 停机
pg_ctl stop -D /var/lib/postgresql/data

# 从基础备份还原
rsync -av /backups/base/ /var/lib/postgresql/data/`,
  restoreConfig: `# postgresql.conf 或 recovery.conf（PG12+ 直接写 postgresql.conf）
restore_command = 'cp /backups/wal/%f %p'
recovery_target_time = '2024-01-15 14:29:00'
recovery_target_action = 'pause'   # 暂停在目标点，确认数据后再 promote`,
  promote: `pg_ctl start -D /var/lib/postgresql/data
# 连接确认数据正确后：
SELECT pg_wal_replay_resume();   -- 解除暂停
# 或：pg_ctl promote  # 提升为主库`,
  delayedStandby: `# 备库 postgresql.conf
standby_mode = on
recovery_min_apply_delay = '30min'  # 备库比主库延迟 30 分钟

# 在延迟备库上暂停回放，查询历史数据
SELECT pg_wal_replay_pause();
-- 查询需要的数据
SELECT * FROM orders WHERE ...;
-- 确认后恢复回放
SELECT pg_wal_replay_resume();`,
  dirtyRead: `-- 停止对该表的所有写入（防止 VACUUM 提前回收）
-- 然后尝试读取死元组：
SELECT * FROM pg_dirtyread('deleted_table') AS t(
  id bigint,
  name text,
  created_at timestamptz
)
WHERE dead;  -- 只看已删除的行`,
} as const

const UNSUPPORTED: PgPitrGuideStrategy = {
  connType: '',
  supported: false,
  snippets: { restoreBase: '', restoreConfig: '', promote: '', delayedStandby: '', dirtyRead: '' },
}

const POSTGRES_TYPES: readonly ConnType[] = ['postgres', 'kingBase', 'openGauss']
const STRATEGIES: Partial<Record<ConnType, PgPitrGuideStrategy>> = Object.fromEntries(
  POSTGRES_TYPES.map(connType => [connType, { connType, supported: true, snippets: POSTGRES_SNIPPETS }]),
)

export function selectPgPitrGuideStrategy(connType?: ConnType | string): PgPitrGuideStrategy {
  return (connType ? STRATEGIES[connType as ConnType] : undefined) ?? UNSUPPORTED
}
