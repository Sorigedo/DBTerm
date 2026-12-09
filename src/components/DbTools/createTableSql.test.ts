import assert from 'node:assert/strict'
import test from 'node:test'
import { buildIndexAlterStatements, validateMysqlExistingIndexEdits } from './createTableSql.ts'

const uniqueIndex = { name: 'g_barcode', columns: 'g_barcode', unique: true, method: 'BTREE' as const }

test('existing MySQL index changes are no longer blocked when source DDL is available', () => {
  assert.equal(validateMysqlExistingIndexEdits([{ ...uniqueIndex, unique: false }], [uniqueIndex]), null)
  assert.equal(validateMysqlExistingIndexEdits([], [uniqueIndex]), null)
  assert.equal(validateMysqlExistingIndexEdits([uniqueIndex, { ...uniqueIndex, name: 'new_idx' }], [uniqueIndex]), null)
})

test('deleting an existing index emits only DROP INDEX and allows save', () => {
  assert.equal(validateMysqlExistingIndexEdits([], [uniqueIndex]), null)
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [], [uniqueIndex]), [
    '  DROP INDEX `g_barcode`',
  ])
})

test('deleting an existing index with unrepresented expression columns is safe', () => {
  const functional = { ...uniqueIndex, name: 'uk_expression', columns: '' }
  assert.equal(validateMysqlExistingIndexEdits([], [functional]), null)
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [], [functional]), [
    '  DROP INDEX `uk_expression`',
  ])
})

test('unrepresented expression index is preserved when another index is added', () => {
  const functional = { ...uniqueIndex, name: 'uk_expression', columns: '' }
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [functional, { ...uniqueIndex, name: 'idx_new' }], [functional]), [
    '  ADD UNIQUE INDEX `idx_new` (`g_barcode`)',
  ])
})

test('changing a mysql index from unique to non-unique produces executable alter clauses', () => {
  const clauses = buildIndexAlterStatements('mysql', 'historical_prod', 'xmg_goods_store_list', [
    { ...uniqueIndex, unique: false },
  ], [uniqueIndex], undefined, "CREATE TABLE `xmg_goods_store_list` (\n  UNIQUE KEY `g_barcode` (`g_barcode`)\n) ENGINE=InnoDB")

  assert.deepEqual(clauses, [
    '  DROP INDEX `g_barcode`',
    '  ADD INDEX `g_barcode` (`g_barcode`)',
  ])
})

test('editing a MySQL index preserves original suffix options while changing its columns', () => {
  const current = { ...uniqueIndex, columns: 'tenant_id, g_barcode', unique: false }
  const ddl = "CREATE TABLE `t` (\n  `g_barcode` varchar(24),\n  `tenant_id` bigint,\n  UNIQUE KEY `g_barcode` (`g_barcode`) USING BTREE COMMENT 'kept' INVISIBLE\n) ENGINE=InnoDB"
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [current], [uniqueIndex], undefined, ddl), [
    '  DROP INDEX `g_barcode`',
    "  ADD INDEX `g_barcode` (`tenant_id`, `g_barcode`) COMMENT 'kept' INVISIBLE",
  ])
})

test('unchanged indexes do not make table ddl dirty', () => {
  assert.deepEqual(
    buildIndexAlterStatements('mysql', 'historical_prod', 'xmg_goods_store_list', [uniqueIndex], [uniqueIndex]),
    [],
  )
})

test('clearing an explicit BTREE method creates an ALTER that omits USING', () => {
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [{ ...uniqueIndex, method: 'DEFAULT' }], [uniqueIndex], undefined, "CREATE TABLE `t` (\n  UNIQUE KEY `g_barcode` (`g_barcode`) USING BTREE\n) ENGINE=InnoDB"), [
    '  DROP INDEX `g_barcode`',
    '  ADD UNIQUE INDEX `g_barcode` (`g_barcode`)',
  ])
})

test('unrepresented functional index is not dropped by an unrelated table edit', () => {
  const functionalIndex = {
    name: 'uk_pos_settlement_plan_code', columns: '', unique: true, method: 'BTREE' as const,
  }
  assert.deepEqual(
    buildIndexAlterStatements('mysql', 'b', 'mc_pos_settlement_company',
      [functionalIndex, { ...uniqueIndex, name: 'idx_new', unique: false }],
      [functionalIndex]),
    ['  ADD INDEX `idx_new` (`g_barcode`)'],
  )
})

test('unrepresented functional index cannot be replaced by a regular index through metadata guesswork', () => {
  const functionalIndex = { name: 'uk_pos_settlement_plan_code', columns: '', unique: true, method: 'BTREE' as const }
  assert.match(validateMysqlExistingIndexEdits([{ ...functionalIndex, columns: 'plan_code' }], [functionalIndex]) ?? '', /复杂索引/)
})

test('all mysql-family engines emit ALTER clauses for removing a regular index', () => {
  for (const connType of ['tidb', 'oceanBase'] as const) {
    assert.deepEqual(
      buildIndexAlterStatements(connType, 'b', 't', [], [uniqueIndex]),
      ['  DROP INDEX `g_barcode`'],
    )
  }
})


test('MySQL fulltext and spatial indexes retain their method when edited', () => {
 for (const method of ['FULLTEXT', 'SPATIAL'] as const) {
  const clauses=buildIndexAlterStatements('mysql','db','t',[{name:'search',columns:'body',unique:false,method}],[])
  assert.ok(clauses[0].includes('ADD '+method+' INDEX'))
 }
})
test('an unnamed new index receives its default name on ALTER too', () => {
 const tick=String.fromCharCode(96)
 assert.deepEqual(buildIndexAlterStatements('mysql','db','t',[{name:'',columns:'body',unique:false,method:'BTREE'}],[]),['  ADD INDEX '+tick+'idx_body'+tick+' ('+tick+'body'+tick+')'])
})

test('editing prefix index fields preserves prefix lengths and descending order', () => {
  const original = { ...uniqueIndex, columns: 'g_barcode, tenant_id' }
  const ddl = "CREATE TABLE `t` (`g_barcode` varchar(255), `tenant_id` bigint, UNIQUE KEY `g_barcode` (`g_barcode`(32) DESC, `tenant_id`) COMMENT 'keep USING BTREE')"
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [{ ...original, columns: 'tenant_id, g_barcode', unique: false }], [original], undefined, ddl), [
    '  DROP INDEX `g_barcode`',
    "  ADD INDEX `g_barcode` (`tenant_id`, `g_barcode`(32) DESC) COMMENT 'keep USING BTREE'",
  ])
})

test('functional index uniqueness can change without replacing its expression', () => {
  const original = { ...uniqueIndex, columns: '' }
  const ddl = "CREATE TABLE `t` (`g_barcode` varchar(255), UNIQUE KEY `g_barcode` ((lower(concat(`g_barcode`, ',x')))) USING BTREE INVISIBLE)"
  assert.equal(validateMysqlExistingIndexEdits([{ ...original, unique: false }], [original], ddl), null)
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [{ ...original, unique: false }], [original], undefined, ddl), [
    '  DROP INDEX `g_barcode`',
    "  ADD INDEX `g_barcode` ((lower(concat(`g_barcode`, ',x')))) INVISIBLE",
  ])
})

test('changing a functional index method keeps its key expression', () => {
  const original = { ...uniqueIndex, columns: '', unique: false }
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [{ ...original, method: 'HASH' }], [original], undefined,
    'CREATE TABLE t (g_barcode varchar(255), KEY `g_barcode` ((lower(`g_barcode`))))'), [
    '  DROP INDEX `g_barcode`', '  ADD INDEX `g_barcode` ((lower(`g_barcode`))) USING HASH',
  ])
})

test('removing every field from an existing ordinary index cannot silently drop it', () => {
  assert.throws(() => buildIndexAlterStatements('mysql', 'db', 't', [{ ...uniqueIndex, columns: '' }], [uniqueIndex]), /至少需要一个字段/)
})

test('switching HASH to BTREE explicitly selects BTREE instead of the engine default', () => {
  const original = { ...uniqueIndex, method: 'HASH' as const }
  assert.deepEqual(buildIndexAlterStatements('mysql', 'db', 't', [uniqueIndex], [original], undefined,
    'CREATE TABLE t (g_barcode varchar(255), UNIQUE KEY `g_barcode` (`g_barcode`) USING HASH)'), [
    '  DROP INDEX `g_barcode`', '  ADD UNIQUE INDEX `g_barcode` (`g_barcode`) USING BTREE',
  ])
})

test('SQL Server drops indexes on their fully qualified table while PostgreSQL qualifies the index schema', () => {
  assert.deepEqual(buildIndexAlterStatements('sqlServer','db','t',[],[uniqueIndex],'sales'), ['DROP INDEX [g_barcode] ON [db].[sales].[t];'])
  assert.deepEqual(buildIndexAlterStatements('postgres','sales','t',[],[uniqueIndex]), ['DROP INDEX "sales"."g_barcode";'])
})

test('editing SQL Server uniqueness preserves clustering, key ordering, includes, filters and storage options', () => {
  const original = {...uniqueIndex,_id:'ix'}
  const ddl = "CREATE TABLE [db].[sales].[t] ([g_barcode] varchar(20));\nCREATE UNIQUE NONCLUSTERED INDEX [g_barcode] ON [db].[sales].[t] ([g_barcode] DESC) INCLUDE ([payload]) WHERE ([enabled] = 1) WITH (FILLFACTOR = 80, PAD_INDEX = ON) ON [fg];"
  assert.deepEqual(buildIndexAlterStatements('sqlServer','db','t',[{...original,unique:false}], [original], 'sales', ddl), [
    'DROP INDEX [g_barcode] ON [db].[sales].[t];',
    'CREATE NONCLUSTERED INDEX [g_barcode] ON [db].[sales].[t] ([g_barcode] DESC) INCLUDE ([payload]) WHERE ([enabled] = 1) WITH (FILLFACTOR = 80, PAD_INDEX = ON) ON [fg];',
  ])
})

test('PostgreSQL rename preserves expression, method, operator classes, INCLUDE, storage parameters and predicate', () => {
  const original = {...uniqueIndex,_id:'ix',columns:''}
  const ddl = "CREATE TABLE sales.t (name text); CREATE UNIQUE INDEX g_barcode ON sales.t USING btree (lower(name) text_pattern_ops DESC NULLS LAST) INCLUDE (payload) WITH (fillfactor=75) WHERE (name <> 'a;CREATE INDEX pretend ON t(x)');"
  assert.deepEqual(buildIndexAlterStatements('postgres','sales','t',[{...original,name:'renamed'}],[original], undefined, ddl), [
    'DROP INDEX "sales"."g_barcode";',
    'CREATE UNIQUE INDEX "renamed" ON "sales"."t" USING btree (lower(name) text_pattern_ops DESC NULLS LAST) INCLUDE (payload) WITH (fillfactor=75) WHERE (name <> \'a;CREATE INDEX pretend ON t(x)\');',
  ])
})

test('changing PostgreSQL key order preserves per-column collation, opclass and direction', () => {
  const original = {...uniqueIndex,_id:'ix',columns:'name, tenant'}
  const ddl = 'CREATE UNIQUE INDEX g_barcode ON sales.t USING btree (name COLLATE "C" text_pattern_ops DESC, tenant ASC) INCLUDE (payload) WHERE active;'
  assert.deepEqual(buildIndexAlterStatements('postgres','sales','t',[{...original, columns:'tenant, name',unique:false}], [original],undefined,ddl),[
    'DROP INDEX "sales"."g_barcode";',
    'CREATE INDEX "g_barcode" ON "sales"."t" USING btree (tenant ASC, name COLLATE "C" text_pattern_ops DESC) INCLUDE (payload) WHERE active;',
  ])
})

test('only changed native indexes require original definitions; unrelated saves and explicit removal remain available', () => {
  const original = {...uniqueIndex,_id:'ix'}
  for (const ct of ['postgres','sqlServer'] as const) {
    assert.deepEqual(buildIndexAlterStatements(ct,'sales','t',[original],[original]),[])
    assert.equal(buildIndexAlterStatements(ct,'sales','t',[original,{...uniqueIndex,name:'new'}],[original]).length,1)
    assert.throws(() => buildIndexAlterStatements(ct,'sales','t',[{...original,unique:false}],[original]), /g_barcode.*原始|原始.*g_barcode/)
  }
})

test('replacing a disabled SQL Server index restores its disabled state using a separate statement', () => {
  const original = {...uniqueIndex,_id:'ix'}
  const ddl = 'CREATE UNIQUE CLUSTERED INDEX [g_barcode] ON [db].[dbo].[t] ([g_barcode] DESC) WITH (FILLFACTOR=90); ALTER INDEX [g_barcode] ON [db].[dbo].[t] DISABLE;'
  assert.deepEqual(buildIndexAlterStatements('sqlServer','db','t',[{...original,name:'next'}],[original],'dbo',ddl),[
    'DROP INDEX [g_barcode] ON [db].[dbo].[t];',
    'CREATE UNIQUE CLUSTERED INDEX [next] ON [db].[dbo].[t] ([g_barcode] DESC) WITH (FILLFACTOR=90);',
    'ALTER INDEX [next] ON [db].[dbo].[t] DISABLE;',
  ])
})

test('changing arithmetic expression keys cannot misidentify their first operand as a simple column', () => {
  const original = {...uniqueIndex,_id:'ix',columns:'a'}
  assert.throws(() => buildIndexAlterStatements('postgres','s','t',[{...original,columns:'b'}],[original],undefined,'CREATE UNIQUE INDEX g_barcode ON s.t ((a + 1));'), /表达式/)
})

test('new PostgreSQL HASH indexes select their requested native method', () => {
  assert.deepEqual(buildIndexAlterStatements('postgres','s','t',[{...uniqueIndex,unique:false,method:'HASH'}],[]),['CREATE INDEX "g_barcode" ON "s"."t" USING hash ("g_barcode");'])
})

test('native source parsing ignores fake index statements inside comments and preserves quoted identifiers', () => {
  const original = {...uniqueIndex, name:'ix]中',_id:'ix',columns:'code'}
  const ddl = "/* CREATE UNIQUE INDEX [ix]]中] ON [wrong] ([wrong]); */ CREATE UNIQUE NONCLUSTERED INDEX [ix]]中] ON [db].[ops].[t] ([code] DESC) INCLUDE ([p]]中文]) WHERE ([code] <> N'x;,)');"
  assert.deepEqual(buildIndexAlterStatements('sqlServer','db','t',[{...original,unique:false}],[original],'ops',ddl),[
    'DROP INDEX [ix]]中] ON [db].[ops].[t];',
    "CREATE NONCLUSTERED INDEX [ix]]中] ON [db].[ops].[t] ([code] DESC) INCLUDE ([p]]中文]) WHERE ([code] <> N'x;,)');",
  ])
})

test('incompatible native index attributes produce a specific error instead of an invalid recreation', () => {
  const original = {...uniqueIndex,_id:'ix'}
  assert.throws(() => buildIndexAlterStatements('postgres','s','t',[{...original,unique:false}],[original],undefined,'CREATE UNIQUE INDEX g_barcode ON s.t (g_barcode) NULLS NOT DISTINCT;'), /NULLS.*唯一/)
  assert.throws(() => buildIndexAlterStatements('sqlServer','db','t',[{...original,unique:false}],[original],'dbo','CREATE UNIQUE INDEX [g_barcode] ON [db].[dbo].[t] ([g_barcode]) WITH (IGNORE_DUP_KEY = ON);'), /IGNORE_DUP_KEY.*唯一/)
})

test('PostgreSQL ON ONLY index scope remains local when its name changes', () => {
  const original = {...uniqueIndex,_id:'ix'}
  assert.deepEqual(buildIndexAlterStatements('postgres','s','t',[{...original,name:'next'}],[original],undefined,'CREATE UNIQUE INDEX g_barcode ON ONLY s.t USING btree (g_barcode);'), [
    'DROP INDEX "s"."g_barcode";', 'CREATE UNIQUE INDEX "next" ON ONLY "s"."t" USING btree (g_barcode);',
  ])
})

test('a semicolon-only predicate literal is not a native index statement boundary', () => {
  const original = {...uniqueIndex,_id:'ix'}
  assert.deepEqual(buildIndexAlterStatements('postgres','s','t',[{...original,name:'next'}],[original],undefined,"CREATE UNIQUE INDEX g_barcode ON s.t (g_barcode) WHERE g_barcode <> ';';"),[
    'DROP INDEX "s"."g_barcode";', 'CREATE UNIQUE INDEX "next" ON "s"."t" (g_barcode) WHERE g_barcode <> \';\';',
  ])
})

test('PostgreSQL-family Foo to foo edits remain case-sensitive and generate the requested key', () => {
  const original = {...uniqueIndex,_id:'ix',name:'ix',columns:'Foo'}
  for (const ct of ['postgres','kingBase','openGauss'] as const) {
    assert.deepEqual(buildIndexAlterStatements(ct,'s','t',[{...original,columns:'foo'}],[original],undefined,'CREATE UNIQUE INDEX ix ON s.t USING btree ("Foo");'),[
      'DROP INDEX "s"."ix";', 'CREATE UNIQUE INDEX "ix" ON "s"."t" USING btree ("foo");',
    ])
  }
})

test('PostgreSQL ix and IX are distinct existing indexes even without UI ids', () => {
  const lower = {...uniqueIndex,name:'ix',columns:'foo'}
  const upper = {...uniqueIndex,name:'IX',columns:'Foo'}
  for (const ct of ['postgres','kingBase','openGauss'] as const) {
    assert.deepEqual(buildIndexAlterStatements(ct,'s','t',[upper,lower],[lower,upper]),[])
    assert.deepEqual(buildIndexAlterStatements(ct,'s','t',[upper],[lower,upper]),['DROP INDEX "s"."ix";'])
  }
})

test('MySQL retains its case-insensitive column comparison', () => {
  const original = {...uniqueIndex,columns:'Foo'}
  assert.deepEqual(buildIndexAlterStatements('mysql','s','t',[{...original,columns:'foo'}],[original]),[])
})

test('a MySQL expression key list can be edited without losing index options or quoting expressions as names', () => {
  const old = {_id:'expr',name:'functional',columns:'',unique:true,method:'BTREE' as const}
  const ddl = "CREATE TABLE t (`code` varchar(255), `tenant_id` int, UNIQUE KEY `functional` ((lower(`code`)), `tenant_id` DESC) COMMENT 'kept' INVISIBLE)"
  const current = {...old,keyParts:['(upper(`code`))','`tenant_id` DESC'],unique:false}
  assert.equal(validateMysqlExistingIndexEdits([current],[old],ddl),null)
  assert.deepEqual(buildIndexAlterStatements('mysql','db','t',[current],[old],undefined,ddl), [
    '  DROP INDEX `functional`', "  ADD INDEX `functional` ((upper(`code`)), `tenant_id` DESC) COMMENT 'kept' INVISIBLE",
  ])
})
test('a PostgreSQL function expression can be replaced while retaining filter and INCLUDE', () => {
  const old = {_id:'expr',name:'functional',columns:'',unique:false,method:'BTREE' as const}
  const ddl = 'CREATE INDEX functional ON public.t USING btree (lower(code), tenant_id DESC) INCLUDE (note) WHERE active;'
  assert.deepEqual(buildIndexAlterStatements('postgres','public','t',[{...old,keyParts:['upper(code)','tenant_id DESC']}],[old],undefined,ddl),[
    'DROP INDEX "public"."functional";', 'CREATE INDEX "functional" ON "public"."t" USING btree (upper(code), tenant_id DESC) INCLUDE (note) WHERE active;',
  ])
})
