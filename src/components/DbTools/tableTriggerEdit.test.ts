import assert from 'node:assert/strict'
import test from 'node:test'
import { buildMysqlTriggerEdits, parseMysqlTriggerRows, mysqlTriggerMetadataQuery } from './tableTriggerEdit.ts'
const original = { _id: 'audit', name: 'audit', timing: 'AFTER' as const, event: 'UPDATE' as const, body: "BEGIN SET @x=1; SET @y='a;b'; END", definer: 'owner@host', sqlMode: 'STRICT_TRANS_TABLES', characterSetClient: 'utf8mb4', collationConnection: 'utf8mb4_bin', actionOrder: 1 }

test('unchanged trigger emits nothing and changing body preserves definer and creation context', () => {
  assert.deepEqual(buildMysqlTriggerEdits('db', 't', [original], [original]), [])
  const edits = buildMysqlTriggerEdits('db', 't', [{...original, body: "BEGIN SET @x=2; SET @y='a;b'; END"}], [original])
  assert.equal(edits.length, 2)
  assert.equal(edits[0].sql, 'DROP TRIGGER `db`.`audit`;')
  assert.equal(edits[1].sql, "CREATE DEFINER=`owner`@`host` TRIGGER `db`.`audit` AFTER UPDATE\nON `db`.`t` FOR EACH ROW\nBEGIN SET @x=2; SET @y='a;b'; END;")
  assert.deepEqual(edits[1].mysqlContext, {sqlMode:'STRICT_TRANS_TABLES',characterSetClient:'utf8mb4',collationConnection:'utf8mb4_bin'})
})

test('existing trigger removal and new trigger creation validate required values', () => {
  assert.deepEqual(buildMysqlTriggerEdits('db', 't', [], [original]), [{sql:'DROP TRIGGER `db`.`audit`;'}])
  const fresh = { _id: 'fresh', name: 'new', timing: 'BEFORE' as const, event: 'INSERT' as const, body: 'SET NEW.v = 1;' }
  assert.equal(buildMysqlTriggerEdits('db','t',[fresh],[])[0].sql, 'CREATE TRIGGER `db`.`new` BEFORE INSERT\nON `db`.`t` FOR EACH ROW\nSET NEW.v = 1;')
  assert.throws(()=>buildMysqlTriggerEdits('db','t',[{...fresh,body:''}],[]),/触发器.*内容/)
  assert.throws(()=>buildMysqlTriggerEdits('db','t',[fresh,{...fresh,_id:'other'}],[]),/触发器.*重名/)
})

test('replacing an earlier trigger preserves its execution order relative to unchanged siblings', () => {
  const later = {...original,_id:'later',name:'later',actionOrder:2}
  const sql = buildMysqlTriggerEdits('db','t',[{...original,body:'SET @x=3'},later],[original,later])[1].sql
  assert.match(sql,/FOR EACH ROW PRECEDES `later`/)
})

test('metadata preserves trigger body, context and ordering and rejects invisible body', () => {
  assert.match(mysqlTriggerMetadataQuery('a\'b','t'),/EVENT_OBJECT_SCHEMA='a''b'/)
  assert.deepEqual(parseMysqlTriggerRows([[original.name,original.timing,original.event,original.body,original.definer,original.sqlMode,original.characterSetClient,original.collationConnection,'1']])[0],original)
  assert.throws(()=>parseMysqlTriggerRows([['hidden','AFTER','INSERT',null]]),/定义不可读/)
})

test('legacy charset trigger edits reach backend encoding preflight with the original context', () => {
  for (const [charset,body] of [['latin1',"SET @note='été'"],['gbk',"SET @note='中文'"]]) {
    const old={...original,characterSetClient:charset,collationConnection:charset==='gbk'?'gbk_chinese_ci':'latin1_swedish_ci'}
    const plans=buildMysqlTriggerEdits('db','t',[{...old,body}],[old])
    assert.equal(plans[1].mysqlContext?.characterSetClient,charset)
    assert.ok(plans[1].sql.includes(body))
  }
})
