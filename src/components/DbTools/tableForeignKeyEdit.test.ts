import assert from 'node:assert/strict'
import test from 'node:test'
import { parseMysqlForeignKeys, buildForeignKeyMetadataQuery, parseForeignKeyRows, buildForeignKeyAlterStatements } from './tableForeignKeyEdit.ts'

const base = { _id: 'fk', name: 'fk_parent', localCols: 'parent_id, tenant_id', refTable: 'parent', refCols: 'id, tenant_id', onDelete: 'RESTRICT', onUpdate: 'CASCADE' }

test('MySQL reads composite cross-database foreign keys without mistaking commas in literals for constraints', () => {
  const keys = parseMysqlForeignKeys("CREATE TABLE `child` (`note` varchar(80) DEFAULT 'a,b', CONSTRAINT `fk``p` FOREIGN KEY (`parent_id`, `tenant_id`) REFERENCES `other-db`.`parent` (`id`, `tenant_id`) ON DELETE SET NULL ON UPDATE CASCADE)")
  assert.equal(keys.length, 1)
  assert.equal(keys[0].name, 'fk`p')
  assert.equal(keys[0].refSchema, 'other-db')
  assert.equal(keys[0].localCols, 'parent_id, tenant_id')
  assert.equal(keys[0].onDelete, 'SET NULL')
  assert.deepEqual(buildForeignKeyAlterStatements('mysql', 'app', 'child', keys, keys), [])
  assert.deepEqual(buildForeignKeyAlterStatements('mysql', 'app', 'child', [{ ...keys[0], onDelete: 'CASCADE' }], keys), [
    'ALTER TABLE `app`.`child` DROP FOREIGN KEY `fk``p`;',
    'ALTER TABLE `app`.`child` ADD CONSTRAINT `fk``p` FOREIGN KEY (`parent_id`, `tenant_id`) REFERENCES `other-db`.`parent` (`id`, `tenant_id`) ON DELETE CASCADE ON UPDATE CASCADE;',
  ])
})

test('PostgreSQL metadata preserves match, deferred validation and composite columns during an edit', () => {
  const original = parseForeignKeyRows({ columns: ['name','local_cols','ref_schema','ref_table','ref_cols','on_delete','on_update','match_clause','extra_clause'], rows: [['fk_parent','["parent_id","tenant_id"]','catalog','parent','["id","tenant_id"]','RESTRICT','CASCADE','MATCH FULL','DEFERRABLE INITIALLY DEFERRED NOT VALID']] })
  assert.deepEqual(buildForeignKeyAlterStatements('postgres', 'public', 'child', [{...original[0], name: 'new_fk'}], original), [
    'ALTER TABLE "public"."child" DROP CONSTRAINT "fk_parent";',
    'ALTER TABLE "public"."child" ADD CONSTRAINT "new_fk" FOREIGN KEY ("parent_id", "tenant_id") REFERENCES "catalog"."parent" ("id", "tenant_id") MATCH FULL ON DELETE RESTRICT ON UPDATE CASCADE DEFERRABLE INITIALLY DEFERRED NOT VALID;',
  ])
  const query = buildForeignKeyMetadataQuery('postgres', 'public', "kid's")!
  assert.match(query, /pg_constraint/)
  assert.match(query, /kid''s/)
  assert.match(query, /condeferrable/)
})

test('SQL Server keeps untrusted, disabled and replication state when replacing a constraint', () => {
  const original = parseForeignKeyRows({columns: ['name','local_cols','ref_schema','ref_table','ref_cols','on_delete','on_update','not_trusted','not_for_replication','is_disabled'], rows: [['fk_parent','["parent_id","tenant_id"]','shared','parent','["id","tenant_id"]','NO_ACTION','CASCADE','true','1','1']]})
  assert.deepEqual(buildForeignKeyAlterStatements('sqlServer','db','child',[{...original[0], name:'next'}],original,'sales'), [
    'ALTER TABLE [db].[sales].[child] DROP CONSTRAINT [fk_parent];',
    'ALTER TABLE [db].[sales].[child] WITH NOCHECK ADD CONSTRAINT [next] FOREIGN KEY ([parent_id], [tenant_id]) REFERENCES [shared].[parent] ([id], [tenant_id]) ON DELETE NO ACTION ON UPDATE CASCADE NOT FOR REPLICATION;',
    'ALTER TABLE [db].[sales].[child] NOCHECK CONSTRAINT [next];',
  ])
  assert.match(buildForeignKeyMetadataQuery('sqlServer','db','child','sales')!, /\[db\]\.sys\.foreign_key_columns/)
})

test('adding and deleting use stable identity while row reordering causes no SQL', () => {
  assert.deepEqual(buildForeignKeyAlterStatements('mysql','app','child',[],[base]), ['ALTER TABLE `app`.`child` DROP FOREIGN KEY `fk_parent`;'])
  assert.equal(buildForeignKeyAlterStatements('mysql','app','child',[base],[]).length,1)
  const other = {...base, _id:'other', name:'other'}
  assert.deepEqual(buildForeignKeyAlterStatements('mysql','app','child',[other,base],[base,other]),[])
})

test('incomplete keys, mismatched arity, malformed metadata and unsupported dialects fail explicitly', () => {
  for (const patch of [{refTable:''},{localCols:''},{refCols:'id'},{onDelete:'CASCADE; DROP TABLE x'}]) {
    assert.throws(() => buildForeignKeyAlterStatements('mysql','app','child',[{...base,...patch}],[]))
  }
  assert.throws(() => parseForeignKeyRows({columns:['name'],rows:[['fk']]}))
  assert.throws(() => buildForeignKeyAlterStatements('sqlite','main','child',[base],[]))
})

test('metadata JSON objects and identifiers containing commas survive a SQL Server round trip', () => {
  const keys = parseForeignKeyRows({columns:['name','local_cols','ref_schema','ref_table','ref_cols','on_delete','on_update'],rows:[['f','[{"name":"local,id"}]','other','p]t','[{"name":"ref,id"}]','NO_ACTION','NO_ACTION']]})
  assert.deepEqual(buildForeignKeyAlterStatements('sqlServer','db','child',keys,[],'dbo'),[
    'ALTER TABLE [db].[dbo].[child] WITH CHECK ADD CONSTRAINT [f] FOREIGN KEY ([local,id]) REFERENCES [other].[p]]t] ([ref,id]) ON DELETE NO ACTION ON UPDATE NO ACTION;',
  ])
})

test('missing referential action cannot silently become NO ACTION', () => {
  assert.throws(() => buildForeignKeyAlterStatements('mysql','app','child',[{...base,onDelete:''}],[]))
})

test('all application MySQL and PostgreSQL family connection types use native foreign-key SQL', () => {
  for (const ct of ['mysql','mariadb','tidb','oceanBase']) assert.match(buildForeignKeyAlterStatements(ct,'app','child',[base],[])[0], /ALTER TABLE `app`\.`child`/)
  for (const ct of ['postgres','kingBase','openGauss']) {
    assert.match(buildForeignKeyAlterStatements(ct,'public','child',[base],[])[0], /ALTER TABLE "public"\."child"/)
    assert.match(buildForeignKeyMetadataQuery(ct,'public','child')!, /pg_constraint/)
  }
})

test('MySQL table options containing parentheses do not enter foreign-key definitions', () => {
  const keys = parseMysqlForeignKeys("CREATE TABLE `child` (`pid` int, CONSTRAINT `f` FOREIGN KEY (`pid`) REFERENCES `p` (`id`)) ENGINE=InnoDB COMMENT='notes (archived)' ")
  assert.equal(keys[0].extraClause, undefined)
})

test('a new foreign key with an empty name uses the advertised automatic name', () => {
  const fk = {_id:'new',name:'',localCols:'tenant_id, parent_id',refTable:'parent',refCols:'tenant_id, id',onDelete:'RESTRICT',onUpdate:'CASCADE'}
  assert.deepEqual(buildForeignKeyAlterStatements('mysql','db','t',[fk],[]),[
    'ALTER TABLE `db`.`t` ADD CONSTRAINT `fk_tenant_id_parent_id` FOREIGN KEY (`tenant_id`, `parent_id`) REFERENCES `parent` (`tenant_id`, `id`) ON DELETE RESTRICT ON UPDATE CASCADE;',
  ])
})
