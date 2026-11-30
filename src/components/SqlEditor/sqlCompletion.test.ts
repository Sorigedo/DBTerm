import assert from 'node:assert/strict'
import test from 'node:test'
import {
  buildSqlCompletionScope,
  extractSelectOutputColumns,
  memberColumnsForAlias,
  selectAliasColumnsBefore,
} from './sqlCompletion.ts'

const nestedOrderSql = `select z. from (
  select t.*, x.records, x.upflag,
    greatest(x.video_uptime,x.video2_uptime) video_upload_time,
    greatest(x1.video_uptime,x1.video2_uptime) video_upload_time1
  from (
    select b.epid, (select ep_title from xmg_epadmin xe where b.epid=xe.epid) ep_title,
      b.deviceid, b.transaction_id from xmg_orders b where b.epid=1
  ) t
  left join xmg_orders_shuidi_year x on t.transaction_id=x.transaction_id
  left join xmg_orders_shuidi x1 on t.transaction_id=x1.transaction_id
) z`

test('outer derived member completion expands nested derived t star in projection order', () => {
  assert.deepEqual(memberColumnsForAlias(nestedOrderSql, {}, 'z', 'mysql'), [
    'epid', 'ep_title', 'deviceid', 'transaction_id', 'records', 'upflag', 'video_upload_time', 'video_upload_time1',
  ])
})

test('nested star expansion uses only local source aliases and metadata, with stable deduplication', () => {
  const sql = `select z. from (select t.*, t.id, 'constant' marker, x.* from
    (select b.*, b.id ID from orders b where exists (select 1 from secrets b)) t
    left join extras x on t.id=x.id) z`
  assert.deepEqual(memberColumnsForAlias(sql, {orders:['id','deviceid'],secrets:['secret'],extras:['id','records']}, 'z', 'mysql'), ['id','deviceid','marker','records'])
})

test('qualified wildcard cannot borrow a same-named alias from another nested source', () => {
  const sql = 'select z. from (select t.*, x.records from (select b.epid from orders b) t join (select t.secret from private t) x on 1=1) z'
  assert.deepEqual(memberColumnsForAlias(sql, {private:['secret']}, 'z', 'mysql'), ['epid','records'])
})

test('unknown wildcard source degrades to explicit outputs without inventing cached columns', () => {
  const sql = 'select z. from (select missing.*, b.*, 1 AS known from unavailable b) z'
  assert.deepEqual(memberColumnsForAlias(sql, {missing:['must_not_leak'],another:['irrelevant']}, 'z', 'mysql'), ['known'])
})

test('unqualified nested star follows FROM and JOIN source order and ignores function stars', () => {
  const sql = 'select z. from (select *, count(*) total from (select id, deviceid from orders) t join (select id, records from extra) x on t.id=x.id) z'
  assert.deepEqual(memberColumnsForAlias(sql, {}, 'z', 'mysql'), ['id','deviceid','records','total'])
})

test('quoted qualified wildcard uses current dialect inside its derived query', () => {
  const sql = 'select z. from (select `t`.* from (select b.epid as `企业编号` from orders b) `t`) z'
  assert.deepEqual(memberColumnsForAlias(sql, {}, 'z', 'mysql'), ['企业编号'])
})

test('nested wildcard expansion never leaks a sibling derived table alias', () => {
  const sql = 'select z. from (select t.* from (select local_id from orders) t join (select t.* from (select secret from private) t) x on 1=1) z'
  assert.deepEqual(memberColumnsForAlias(sql, {}, 'z', 'mysql'), ['local_id'])
})

test('star expansion stays inside its select arm and statement', () => {
  const schema = {orders:['id'],secrets:['secret']}
  assert.deepEqual(extractSelectOutputColumns('select * from orders union select * from secrets', 'mysql', schema), ['id'])
  assert.deepEqual(extractSelectOutputColumns('select * from orders; select * from secrets', 'mysql', schema), ['id'])
})

const inventorySql = `
select
  (select xe.epid from xmg_epadmin xe where xe.agent_epid=xe.epid) agent_epid,
  t.epid,
  t.device,
  t.kind_num
from (
  select b.deviceid,
    (select xd.epid from xmg_device xd where b.deviceid=xd.deviceid) epid,
    count(distinct b.skuid) kind_num from xmg_device_viewsku b
  group by b.deviceid having kind_num >= 100 order by kind_num desc
) t
`

test('member completion resolves table aliases inside subqueries', () => {
  const dbSchema = {
    xmg_device_viewsku: ['deviceid', 'skuid', 'device'],
    xmg_device: ['deviceid', 'epid'],
  }

  assert.deepEqual(memberColumnsForAlias(inventorySql, dbSchema, 'b', 'mysql'), [
    'deviceid',
    'skuid',
    'device',
  ])
})

test('member completion resolves derived table output columns', () => {
  const dbSchema = {
    xmg_device_viewsku: ['deviceid', 'skuid', 'device'],
    xmg_device: ['deviceid', 'epid'],
  }

  assert.deepEqual(memberColumnsForAlias(inventorySql, dbSchema, 't', 'mysql'), [
    'deviceid',
    'epid',
    'kind_num',
  ])
})

test('select output completion includes computed aliases before cursor', () => {
  const pos = inventorySql.indexOf('kind_num desc')
  assert.deepEqual(selectAliasColumnsBefore(inventorySql, pos, 'mysql'), [
    'deviceid',
    'epid',
    'kind_num',
  ])
})

test('mysql-family parsing accepts backticks but not sql server brackets', () => {
  const mysqlSql = 'select `o`.`order id` as `order id` from `orders` `o`'
  assert.deepEqual(extractSelectOutputColumns(mysqlSql, 'mysql'), ['order id'])
  assert.deepEqual(buildSqlCompletionScope(mysqlSql, 'mysql').aliases, {
    orders: 'orders',
    o: 'orders',
  })

  const bracketSql = 'select [o].[order id] from [orders] [o]'
  assert.deepEqual(buildSqlCompletionScope(bracketSql, 'mysql').aliases, {})
})

test('postgres-family parsing accepts double quoted identifiers', () => {
  const pgSql = 'select "u"."user name" as "user name" from "users" as "u"'
  assert.deepEqual(extractSelectOutputColumns(pgSql, 'postgres'), ['user name'])
  assert.deepEqual(buildSqlCompletionScope(pgSql, 'postgres').aliases, {
    users: 'users',
    u: 'users',
  })
})

test('sql server parsing accepts bracket identifiers', () => {
  const ssSql = 'select [o].[order id] as [order id] from [dbo].[orders] as [o]'
  assert.deepEqual(extractSelectOutputColumns(ssSql, 'sqlServer'), ['order id'])
  assert.deepEqual(buildSqlCompletionScope(ssSql, 'sqlServer').aliases, {
    orders: 'dbo.orders',
    o: 'dbo.orders',
  })
})

test('member completion keeps schema qualified table aliases', () => {
  const sql = 'select * from mysql.proc b where b.bo'
  const dbSchema = {
    'mysql.proc': ['db', 'name', 'body', 'body_utf8'],
  }

  assert.deepEqual(buildSqlCompletionScope(sql, 'mysql').aliases, {
    proc: 'mysql.proc',
    b: 'mysql.proc',
  })
  assert.deepEqual(memberColumnsForAlias(sql, dbSchema, 'b', 'mysql'), [
    'db',
    'name',
    'body',
    'body_utf8',
  ])
})
