import assert from 'node:assert/strict'
import test from 'node:test'
import { parseIndexKeyParts } from './indexKeyParts.ts'

test('mixed expressions, identifiers, prefix lengths, order and literal commas remain complete key parts', () => {
  assert.deepEqual(parseIndexKeyParts("(lower(concat(`code`, ',x'))), `tenant_id` DESC, `name`(32)"), ["(lower(concat(`code`, ',x')))",'`tenant_id` DESC','`name`(32)'])
  assert.deepEqual(parseIndexKeyParts('lower("code"), "tenant" DESC NULLS LAST'), ['lower("code")','"tenant" DESC NULLS LAST'])
})
test('empty, incomplete and multiple-statement key lists are rejected', () => {
  for (const text of ['', 'x,', ',x','lower(x','x); DROP TABLE t; --','x /* comment */','x --comment',"lower('oops)"]) assert.throws(()=>parseIndexKeyParts(text))
  assert.deepEqual(parseIndexKeyParts("(concat('a;b', `code`))"), ["(concat('a;b', `code`))"])
})

test('dollar strings are only opaque for PostgreSQL, never for MySQL or SQL Server', () => {
  const text='$x$); DROP TABLE victim; SELECT (1$x$'
  assert.throws(()=>parseIndexKeyParts(text,'mysql'))
  assert.throws(()=>parseIndexKeyParts('$x$), ADD COLUMN owned INT, ADD INDEX injected ($x$','mysql'))
  assert.throws(()=>parseIndexKeyParts(text,'sqlServer'))
  assert.deepEqual(parseIndexKeyParts("lower($x$a,b$x$)",'postgres'),['lower($x$a,b$x$)'])
})
