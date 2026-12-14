import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const source=readFileSync(new URL('./schemaArchiveExport.ts',import.meta.url),'utf8')
const tableExport=readFileSync(new URL('../../src-tauri/src/commands/db_table_export/export.rs',import.meta.url),'utf8')
const mysqlExport=readFileSync(new URL('../../src-tauri/src/commands/db_table_export/strategies/mysql.rs',import.meta.url),'utf8')
const mysqlQuery=readFileSync(new URL('../../src-tauri/src/commands/db_table_export/strategies/query/mysql.rs',import.meta.url),'utf8')

test('MySQL archive object SQL comes with session context from one backend request',()=>{
  assert.match(source,/get_mysql_archive_object_sql/)
  assert.match(source,/if \(mysql\)/)
  assert.match(source,/header: `\$\{context\}\$\{ddl\}`/)
})

test('table DDL header and row stream retain one backend MySQL session',()=>{
  assert.equal((tableExport.match(/strategies::open_mysql_export_session\(/g)||[]).length,1)
  const snapshot=tableExport.indexOf('strategies::prepare_mysql_sql_export(')
  const ddlRead=tableExport.indexOf('strategies::mysql_read_create_table(')
  const sessionHeader=tableExport.indexOf('strategies::mysql_session_header(')
  const rowStream=tableExport.indexOf('let mysql_conn = mysql_export_session.as_mut()')
  assert.ok(snapshot >= 0 && snapshot < ddlRead && ddlRead < sessionHeader && sessionHeader < rowStream)
  assert.match(tableExport,/let mut mysql_export_session = if strategy == ExportStrategy::Mysql/)
  assert.match(tableExport,/strategies::prepare_mysql_sql_export\([\s\S]*?mysql_export_session\.as_mut\(\)/)
  assert.match(tableExport,/strategies::mysql_read_create_table\(&mut \*conn/)
  assert.match(tableExport,/strategies::mysql_session_header\(&mut \*conn/)
  assert.match(tableExport,/mysql_conn,\s*&duck_pool/)

  const snapshotPlan=mysqlExport.slice(mysqlExport.indexOf('fn snapshot_plan('),mysqlExport.indexOf('pub async fn read_create_table('))
  const isolation=snapshotPlan.indexOf('SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ')
  const consistentSnapshot=snapshotPlan.indexOf('START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY')
  const ddlLock=snapshotPlan.indexOf('SELECT * FROM {table_ref} LIMIT 0')
  assert.ok(isolation >= 0 && isolation < consistentSnapshot && consistentSnapshot < ddlLock)
  assert.match(mysqlQuery,/let conn = mysql_conn\.ok_or\("MySQL 导出会话不存在"\)/)
  assert.match(mysqlQuery,/sqlx::query\(&sql\)\.fetch\(conn\)/)
})

test('routine creation database collation cannot silently change during archive replay',()=>{
  assert.ok(source.indexOf('例程归档暂不支持可靠重放创建时数据库排序规则')<source.indexOf('db_create_export_workspace'))
})
