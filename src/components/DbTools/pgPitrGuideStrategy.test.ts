import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types/index.ts'
import { selectPgPitrGuideStrategy } from './pgPitrGuideStrategy.ts'

test('routes the PITR guide snippets for every supported PostgreSQL ConnType', () => {
  const supported: ConnType[] = ['postgres', 'kingBase', 'openGauss']
  const postgres = selectPgPitrGuideStrategy('postgres')
  for (const connType of supported) {
    const strategy = selectPgPitrGuideStrategy(connType)
    assert.equal(strategy.supported, true, connType)
    assert.deepEqual(strategy.snippets, postgres.snippets, connType)
  }

  assert.match(postgres.snippets.restoreBase, /pg_ctl stop -D \/var\/lib\/postgresql\/data/)
  assert.match(postgres.snippets.restoreConfig, /recovery_target_time = '2024-01-15 14:29:00'/)
  assert.match(postgres.snippets.promote, /SELECT pg_wal_replay_resume\(\);/)
  assert.match(postgres.snippets.delayedStandby, /SELECT pg_wal_replay_pause\(\);/)
  assert.match(postgres.snippets.dirtyRead, /SELECT \* FROM pg_dirtyread\('deleted_table'\)/)
})

test('uses an explicit unsupported path for non-PostgreSQL ConnTypes', () => {
  for (const connType of ['mysql', 'redis', 'mongodb', 'legacy-db']) {
    assert.equal(selectPgPitrGuideStrategy(connType).supported, false, connType)
  }
})
