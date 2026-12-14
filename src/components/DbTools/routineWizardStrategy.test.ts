import assert from 'node:assert/strict'
import test from 'node:test'
import type { ConnType } from '../../types'
import { buildRoutineWizardDdl, routineTypeNeedsLength, routineWizardTypes } from './routineWizardStrategy.ts'

const connTypes: ConnType[] = [
  'local', 'ssh', 'mysql', 'postgres', 'sqlite', 'redis', 'tidb', 'oceanBase',
  'mariadb', 'kingBase', 'openGauss', 'clickHouse', 'mongodb', 'duckdb', 'sqlServer', 'oracle',
]

test('routes routine type menus for every ConnType without broadening the existing menu matrix', () => {
  for (const type of connTypes) {
    const expected = ['postgres', 'kingBase', 'openGauss'].includes(type) ? 'SMALLINT'
      : type === 'sqlServer' ? 'TINYINT' : type === 'oracle' ? 'NUMBER'
        : type === 'clickHouse' ? 'Int8' : 'TINYINT'
    assert.equal(routineWizardTypes(type)[0], expected, type)
  }
})

test('preserves high-risk routine DDL by engine family and explicit legacy fallback', () => {
  for (const type of connTypes) {
    const pg = ['postgres', 'kingBase', 'openGauss'].includes(type)
    const mysql = ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(type)
    const result = buildRoutineWizardDdl({
      connType: type, kind: 'function', name: 'f`"', params: [{ name: 'p`"', type: 'VARCHAR', length: '12 / 2', mode: 'INOUT' }],
      retType: 'DECIMAL', retLen: '10, 2', deterministic: false, dataAccess: '', sqlSecurity: 'INVOKER',
    })
    assert.ok(result.startsWith(pg ? 'CREATE OR REPLACE FUNCTION ' : 'CREATE FUNCTION '), type)
    assert.ok(result.includes('DECIMAL(10,2)'), type)
    const quotedName = ['mysql','mariadb','tidb','oceanBase','clickHouse'].includes(type) ? '`f``"`'
      : type === 'sqlServer' ? '[f`"]' : '"f`"""'
    assert.ok(result.startsWith(`CREATE ${pg ? 'OR REPLACE ' : ''}FUNCTION ${quotedName}(`), type)
    assert.equal(result.includes('SQL SECURITY INVOKER'), mysql, type)
  }
  assert.equal(routineTypeNeedsLength('DOUBLE PRECISION'), true)
  assert.equal(routineTypeNeedsLength('INT(11)'), false)
})

test('preserves procedure parameter modes and per-engine procedure templates', () => {
  const pg = buildRoutineWizardDdl({
    connType: 'kingBase', kind: 'procedure', name: 'p', params: [{ name: 'out_value', type: 'INT', length: '', mode: 'OUT' }],
    retType: 'INT', retLen: '', deterministic: false, dataAccess: '', sqlSecurity: '',
  })
  assert.equal(pg, [
    'CREATE OR REPLACE PROCEDURE "p"(OUT "out_value" INT)', 'AS $$', 'BEGIN', '  -- 在此编写过程体', 'END;', '$$ LANGUAGE plpgsql;',
  ].join('\n'))
  const mysql = buildRoutineWizardDdl({
    connType: 'mariadb', kind: 'procedure', name: 'p', params: [{ name: 'out_value', type: 'INT', length: '', mode: 'OUT' }],
    retType: 'INT', retLen: '', deterministic: false, dataAccess: '', sqlSecurity: '',
  })
  assert.equal(mysql, ['CREATE PROCEDURE `p`(OUT `out_value` INT)', 'BEGIN', '  -- 在此编写过程体', 'END'].join('\n'))
})
