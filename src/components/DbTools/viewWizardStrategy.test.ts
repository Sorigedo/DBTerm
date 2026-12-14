import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { buildViewWizardDdl } from './viewWizardStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('preserves view wizard declaration and identifier escaping for every ConnType', async () => {
  for (const connType of connTypes) {
    const sql = await buildViewWizardDdl(connType, 'v`"')
    const quote = connType === 'sqlServer' ? '[v`"]'
      : ['postgres','kingBase','openGauss','sqlite','duckdb','oracle'].includes(connType) ? '"v`"""' : '`v``"`'
    assert.ok(sql.startsWith(`CREATE OR REPLACE VIEW ${quote} AS\n`), connType)
    assert.match(sql, /SELECT\s+\*/)
    assert.match(sql, /FROM\s+table_name/)
  }
})
