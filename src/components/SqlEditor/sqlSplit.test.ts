import assert from 'node:assert/strict'
import test from 'node:test'
import { hasMysqlUserVariable, isMysqlOnlyScript, splitSqlStatements } from './sqlSplit.ts'

test('mysql delimiter directives split routine body as one statement', () => {
  const sql = `DELIMITER //
CREATE PROCEDURE p()
BEGIN
  SELECT 1;
  SELECT 2;
END//
DELIMITER ;
SELECT 3;`

  assert.deepEqual(splitSqlStatements(sql, 'mysql'), [
    `CREATE PROCEDURE p()
BEGIN
  SELECT 1;
  SELECT 2;
END`,
    'SELECT 3',
  ])
})

test('delimiter directive is ignored outside mysql family', () => {
  const sql = `DELIMITER //
SELECT 1//`

  assert.deepEqual(splitSqlStatements(sql, 'postgres'), [
    `DELIMITER //
SELECT 1//`,
  ])
})

test('sql server go batch separator is dialect scoped', () => {
  const sql = `SELECT 1;
GO
SELECT 2;`

  assert.deepEqual(splitSqlStatements(sql, 'sqlServer'), ['SELECT 1', 'SELECT 2'])
  assert.deepEqual(splitSqlStatements(sql, 'mysql'), ['SELECT 1', 'GO\nSELECT 2'])
})

test('sql server GO count repeats the preceding batch', () => {
  assert.deepEqual(splitSqlStatements('SELECT 1\nGO 3\nSELECT 2\nGO\n', 'sqlServer'), [
    'SELECT 1', 'SELECT 1', 'SELECT 1', 'SELECT 2',
  ])
  assert.deepEqual(splitSqlStatements('SELECT 1\nGO 0\nSELECT 2', 'sqlServer'), ['SELECT 1', 'SELECT 2'])
})

test('oracle slash on its own line ends a plsql block', () => {
  const sql = `BEGIN
  NULL;
END;
/
SELECT 1 FROM dual;`

  assert.deepEqual(splitSqlStatements(sql, 'oracle'), [
    `BEGIN
  NULL;
END;`,
    'SELECT 1 FROM dual',
  ])
})

test('mysql user variable detection ignores comments and strings', () => {
  assert.equal(hasMysqlUserVariable('SET @sql := "SELECT 1"'), true)
  assert.equal(hasMysqlUserVariable('SELECT @sql'), true)
  assert.equal(hasMysqlUserVariable("SELECT 'a@b'"), false)
  assert.equal(hasMysqlUserVariable('-- @sql\nSELECT 1'), false)
})

test('detects mysql-only migration syntax', () => {
  assert.equal(isMysqlOnlyScript('SET @schema_name := DATABASE(); PREPARE stmt FROM @sql;'), true)
  assert.equal(isMysqlOnlyScript('SELECT * FROM "users" WHERE id = 1'), false)
  assert.equal(isMysqlOnlyScript("SELECT 'EXECUTE foo'"), false)
  assert.equal(isMysqlOnlyScript('SELECT * FROM information_schema.columns'), false)
  assert.equal(isMysqlOnlyScript('EXECUTE dbo.proc'), false)
  assert.equal(isMysqlOnlyScript("SELECT data #>> '{path}' FROM t"), false)
  assert.equal(isMysqlOnlyScript('SELECT * FROM `users`'), true)
})

test('postgres family preserves dollar-quoted bodies and tagged strings', () => {
  for (const dialect of ['postgres', 'kingBase', 'openGauss']) {
    const body = "DO $$ BEGIN PERFORM 1; PERFORM 2; END $$"
    assert.deepEqual(splitSqlStatements(`${body}; SELECT $tag$a;'b;--c$tag$; SELECT 3;`, dialect), [
      body, "SELECT $tag$a;'b;--c$tag$", 'SELECT 3',
    ])
  }
})

test('postgres dollar quote delimiters match exactly and respect identifier boundaries', () => {
  assert.deepEqual(splitSqlStatements('SELECT $x$a;$$;b$x$; SELECT $1; SELECT foo$tag$; SELECT 4;', 'postgres'), [
    'SELECT $x$a;$$;b$x$', 'SELECT $1', 'SELECT foo$tag$', 'SELECT 4',
  ])
  assert.deepEqual(splitSqlStatements('SELECT $$unfinished; body', 'postgres'), ['SELECT $$unfinished; body'])
  assert.deepEqual(splitSqlStatements("SELECT '$$;'; -- $$\nSELECT 2;", 'postgres'), [
    "SELECT '$$;'", '-- $$\nSELECT 2',
  ])
})

test('mysql family retains custom dollar delimiter and session statement ordering', () => {
  for (const dialect of ['mysql', 'mariadb', 'tidb', 'oceanBase']) {
    assert.deepEqual(splitSqlStatements(`DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END$$\nDELIMITER ;\nSET @s = 'SELECT 3'; PREPARE stmt FROM @s; EXECUTE stmt; DEALLOCATE PREPARE stmt;`, dialect), [
      'CREATE PROCEDURE p() BEGIN SELECT 1; SELECT 2; END', "SET @s = 'SELECT 3'",
      'PREPARE stmt FROM @s', 'EXECUTE stmt', 'DEALLOCATE PREPARE stmt',
    ])
    assert.deepEqual(splitSqlStatements('START TRANSACTION; UPDATE t SET n=n+1; ROLLBACK;', dialect), [
      'START TRANSACTION', 'UPDATE t SET n=n+1', 'ROLLBACK',
    ])
  }
})
