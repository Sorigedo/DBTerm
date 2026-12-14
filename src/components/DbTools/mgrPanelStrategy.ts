import type { ConnType } from '../../types'

export interface MgrMember {
  memberId: string
  memberHost: string
  memberPort: number
  memberState: string
  memberRole: string
  memberVersion: string
}

export interface SemiSyncStatus {
  name: string
  value: string
}

export interface SemiSyncSummary {
  masterOn: boolean
  clients: number
  txNoAck: number
}

export interface MgrPanelStrategy {
  supported: boolean
  unsupportedReason: string | null
  memberSql: string
  semiSyncSql: string
  mapMembers(rows: (string | null)[][]): MgrMember[]
  mapSemiSync(rows: (string | null)[][]): SemiSyncStatus[]
  summarizeSemiSync(status: SemiSyncStatus[]): SemiSyncSummary
}

const MEMBER_SQL = `SELECT MEMBER_ID, MEMBER_HOST, MEMBER_PORT, MEMBER_STATE, MEMBER_ROLE,
               COALESCE(MEMBER_VERSION, '') AS MEMBER_VERSION
              FROM performance_schema.replication_group_members
              ORDER BY MEMBER_ROLE, MEMBER_HOST`
const SEMI_SYNC_SQL = `SHOW GLOBAL STATUS WHERE Variable_name LIKE 'Rpl_semi_sync%'`

const UNSUPPORTED_REASONS: Partial<Record<ConnType, string>> = {
  mariadb: 'MariaDB 使用 Galera 集群而非 MySQL 组复制（MGR），无 performance_schema.replication_group_members；半同步变量名也不同。',
  tidb: 'TiDB 为分布式架构，使用 Raft 多副本，不支持 MySQL 的 MGR 组复制与半同步复制，相关视图不存在。',
  oceanBase: 'OceanBase 为分布式架构，使用 Paxos 多副本，不支持 MySQL 的 MGR 组复制与半同步复制，相关视图不存在。',
}

export function selectMgrPanelStrategy(connType: ConnType | string): MgrPanelStrategy {
  const unsupportedReason = UNSUPPORTED_REASONS[connType as ConnType] ?? null
  return {
    supported: unsupportedReason === null,
    unsupportedReason,
    memberSql: MEMBER_SQL,
    semiSyncSql: SEMI_SYNC_SQL,
    mapMembers: rows => rows.map(row => ({
      memberId: String(row[0] ?? ''),
      memberHost: String(row[1] ?? ''),
      memberPort: Number(row[2] ?? 0),
      memberState: String(row[3] ?? ''),
      memberRole: String(row[4] ?? ''),
      memberVersion: String(row[5] ?? ''),
    })),
    mapSemiSync: rows => rows.map(row => ({ name: String(row[0] ?? ''), value: String(row[1] ?? '') })),
    summarizeSemiSync(status) {
      const values: Record<string, string> = {}
      status.forEach(item => { values[item.name] = item.value })
      return {
        masterOn: values.Rpl_semi_sync_master_status === 'ON',
        clients: Number(values.Rpl_semi_sync_master_clients ?? 0),
        txNoAck: Number(values.Rpl_semi_sync_master_no_tx ?? 0),
      }
    },
  }
}
