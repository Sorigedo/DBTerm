import type { ConnType } from '../../types'

export interface MariaGtid {
  slavePos: string
  binlogPos: string
  currentPos: string
}

export interface MariaSlaveChannel {
  connectionName: string
  masterHost: string
  masterPort: string
  ioRunning: string
  sqlRunning: string
  lagSecs: number | null
  masterLogFile: string
  readMasterLogPos: string
  lastError: string
}

export interface ReplicationPanelStrategy {
  isMaria: boolean
  gtidSql: string | null
  channelsSql: string | null
  mapGtid(rows: (string | null)[][]): MariaGtid
  mapChannels(columns: string[], rows: (string | null)[][]): MariaSlaveChannel[]
}

const MARIA_GTID_SQL = "SHOW GLOBAL VARIABLES WHERE Variable_name IN ('gtid_slave_pos','gtid_binlog_pos','gtid_current_pos')"

const EMPTY_GTID: MariaGtid = { slavePos: '', binlogPos: '', currentPos: '' }

const NO_MARIA_STRATEGY: Omit<ReplicationPanelStrategy, 'isMaria'> = {
  gtidSql: null,
  channelsSql: null,
  mapGtid: () => ({ ...EMPTY_GTID }),
  mapChannels: () => [],
}

const MARIA_STRATEGY: Omit<ReplicationPanelStrategy, 'isMaria'> = {
  gtidSql: MARIA_GTID_SQL,
  channelsSql: 'SHOW ALL SLAVES STATUS',
  mapGtid(rows) {
    const values: Record<string, string> = {}
    for (const row of rows) values[String(row[0] ?? '')] = String(row[1] ?? '')
    return {
      slavePos: values.gtid_slave_pos ?? '',
      binlogPos: values.gtid_binlog_pos ?? '',
      currentPos: values.gtid_current_pos ?? '',
    }
  },
  mapChannels(columns, rows) {
    const cols = columns.map(column => column.toUpperCase())
    const idx = (name: string) => cols.indexOf(name)
    return rows.map(row => {
      const lag = row[idx('SECONDS_BEHIND_MASTER')]
      return {
        connectionName: String(row[idx('CONNECTION_NAME')] ?? ''),
        masterHost: String(row[idx('MASTER_HOST')] ?? ''),
        masterPort: String(row[idx('MASTER_PORT')] ?? ''),
        ioRunning: String(row[idx('SLAVE_IO_RUNNING')] ?? ''),
        sqlRunning: String(row[idx('SLAVE_SQL_RUNNING')] ?? ''),
        lagSecs: lag !== null && lag !== undefined ? Number(lag) : null,
        masterLogFile: String(row[idx('MASTER_LOG_FILE')] ?? ''),
        readMasterLogPos: String(row[idx('READ_MASTER_LOG_POS')] ?? ''),
        lastError: String(row[idx('LAST_ERROR')] ?? ''),
      }
    })
  },
}

export function selectReplicationPanelStrategy(connType: ConnType | string): ReplicationPanelStrategy {
  const isMaria = connType === 'mariadb'
  return { isMaria, ...(isMaria ? MARIA_STRATEGY : NO_MARIA_STRATEGY) }
}
