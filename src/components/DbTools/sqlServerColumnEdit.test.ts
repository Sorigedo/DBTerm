import assert from 'node:assert/strict'
import test from 'node:test'
import { buildSqlServerColumnAlter as build, hydrateSqlServerColumns, hydrateSqlServerTableComment, type SqlServerEditColumn } from './sqlServerColumnEdit.ts'

const col = (patch: Partial<SqlServerEditColumn> = {}): SqlServerEditColumn => ({
  _id: 'v', name: 'value', baseType: 'NVARCHAR', length: '64', unsigned: false,
  nullable: true, primaryKey: false, autoIncrement: false, defaultType: 'none', defaultValue: '', comment: '', collation: '', ...patch,
})
const ddl = (definition: string) => `CREATE TABLE [dbo].[items] (\n  ${definition}\n);`
const run = (original: SqlServerEditColumn, next: SqlServerEditColumn, currentDdl = ddl('[value] nvarchar(64) COLLATE [Latin1_General_100_BIN2] NULL')) =>
  build({ schema: 'db', table: 'items', cols: [next], origCols: [original], currentDdl })

test('no-op and pure row movement never rebuild columns, even without DDL', () => {
  assert.deepEqual(run(col(), col(), ''), [])
  assert.deepEqual(build({schema:'db',table:'items',origCols:[col(),col({_id:'b',name:'b'})],cols:[col({_id:'b',name:'b'}),col()],currentDdl:''}), [])
})
test('native ALTER COLUMN combines length and nullability and preserves the original collation', () => {
  assert.deepEqual(run(col(), col({length:'128',nullable:false})), [
    'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [value] NVARCHAR(128) COLLATE [Latin1_General_100_BIN2] NOT NULL;',
  ])
})
test('default replacement drops the original named constraint before rename and alter, then restores its name', () => {
  const original = col({defaultType:'custom',defaultValue:"(N'old')"})
  assert.deepEqual(run(original, {...original,name:"new']",length:'128',defaultValue:"(N'a''中')"}, ddl("[value] nvarchar(64) NULL CONSTRAINT [DF_]]old] DEFAULT (N'old')")), [
    'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [DF_]]old];',
    "EXEC [db].sys.sp_rename N'[dbo].[items].[value]', N'new'']', N'COLUMN';",
    "ALTER TABLE [db].[dbo].[items] ALTER COLUMN [new']]] NVARCHAR(128) NULL;",
    "ALTER TABLE [db].[dbo].[items] ADD CONSTRAINT [DF_]]old] DEFAULT (N'a''中') FOR [new']]];",
  ])
})
test('named defaults can be removed, and unchanged defaults survive a type change', () => {
  const original=col({defaultType:'custom',defaultValue:'((0))'})
  const source=ddl('[value] nvarchar(64) NULL CONSTRAINT [DF_value] DEFAULT ((0))')
  assert.deepEqual(run(original,{...original,defaultType:'none'},source),['ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [DF_value];'])
  const sql=run(original,{...original,length:'128'},source)
  assert.match(sql[0],/DROP CONSTRAINT \[DF_value\]/)
  assert.match(sql[2],/ADD CONSTRAINT \[DF_value\] DEFAULT \(\(0\)\) FOR \[value\]/)
})
test('comment add/update/delete uses selected database and schema and Unicode escaping', () => {
  for (const [before,after,procedure] of [['',"中'文",'add'],['old','new','update'],['old','','drop']]) {
    const sql=build({schema:'d]b',ssSchema:"s']",table:'t]',origCols:[col({comment:before})],cols:[col({comment:after})],currentDdl:''})
    assert.equal(sql.length,1)
    assert.match(sql[0],new RegExp(`EXEC \\[d\\]\\]b\\].sys.sp_${procedure}extendedproperty`))
    assert.ok(sql[0].includes("@level0name=N's'']'"))
    if(after) assert.ok(sql[0].includes(`@value=N'${after.replaceAll("'","''")}'`))
  }
})
test('adding and deleting columns names defaults and drops default before its column', () => {
  const sql=build({schema:'db',table:'items',origCols:[col()],cols:[col({_id:'new',name:'added',defaultType:'zero',nullable:false,autoIncrement:false,baseType:'BIGINT',length:''})],currentDdl:ddl('[value] nvarchar(64) NULL CONSTRAINT [DF_value] DEFAULT ((0))')})
  assert.equal(sql[0],'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [DF_value];')
  assert.equal(sql[1],'ALTER TABLE [db].[dbo].[items] DROP COLUMN [value];')
  assert.match(sql[2],/^ALTER TABLE \[db\].\[dbo\].\[items\] ADD \[added\] BIGINT NOT NULL CONSTRAINT \[DF_.*\] DEFAULT 0;$/)
})
test('identity attributes stay in place during native type widening; changing identity itself is explicit', () => {
  const source=ddl('[value] int IDENTITY(-12,7) NOT FOR REPLICATION NOT NULL')
  const original=col({baseType:'INT',length:'',nullable:false,autoIncrement:true})
  assert.deepEqual(run(original,{...original,baseType:'BIGINT'},source),['ALTER TABLE [db].[dbo].[items] ALTER COLUMN [value] BIGINT NOT NULL;'])
  assert.throws(()=>run(original,{...original,autoIncrement:false},source),/IDENTITY/)
})
test('computed columns allow rename/comment but reject physical attributes without materializing their expression', () => {
  const source=ddl("[value] AS (nullif(N'a,b)',N'')) PERSISTED NOT NULL")
  assert.match(run(col(),col({name:'renamed'}),source)[0],/sp_rename/)
  assert.throws(()=>run(col(),col({length:'100'}),source),/计算列/)
})
test('unrecognized or missing original definitions reject only unsafe edits', () => {
  assert.throws(()=>run(col(),col({length:'100'}),''),/原始.*定义/)
  assert.throws(()=>run(col(),col({length:'100'}),ddl('[value] nvarchar(64) ENCRYPTED WITH (COLUMN_ENCRYPTION_KEY=[key]) NULL')),/无法.*属性|不支持.*属性/)
  assert.throws(()=>run(col(),col({defaultType:'zero'}),ddl('[value] nvarchar(64) NULL DEFAULT ((1))')),/默认约束.*名称/)
  assert.match(run(col(),col({primaryKey:true}))[1], /ADD CONSTRAINT \[PK_.*PRIMARY KEY NONCLUSTERED \(\[value\] ASC\)/)
})
test('DDL scanner does not split commas, parentheses or brackets inside escaped strings and identifiers', () => {
  const original=col({name:'v]中',defaultType:'custom',defaultValue:"(N'a,b)''x')"})
  const source=ddl("[other] AS (concat(N'(', N',')),\n [v]]中] nvarchar(64) COLLATE [Latin1_General_100_BIN2] NULL CONSTRAINT [DF_x] DEFAULT (N'a,b)''x')")
  const sql=run(original,{...original,length:'128'},source)
  assert.match(sql[1],/ALTER COLUMN \[v\]\]中\] NVARCHAR\(128\) COLLATE/)
  assert.ok(sql[2].includes("DEFAULT (N'a,b)''x')"))
})


test('hydrate uses catalog identity/collation/default and extension properties rather than incomplete summaries', () => {
  const source=ddl('[value] int IDENTITY(-12,7) NOT FOR REPLICATION NOT NULL') + `
DECLARE @dbterm_property_value sql_variant;
SET @dbterm_property_value = CONVERT(nvarchar(20), N'a''中\r\nGO' COLLATE [Latin1_General_100_BIN2]) COLLATE [Latin1_General_100_BIN2];
EXEC sys.sp_addextendedproperty @name=N'MS_Description', @value=@dbterm_property_value, @level0type=N'SCHEMA', @level0name=N'dbo', @level1type=N'TABLE', @level1name=N'items', @level2type=N'COLUMN', @level2name=N'value';`
  const [result]=hydrateSqlServerColumns(source,[col({baseType:'INT',length:'',nullable:false})])
  assert.equal(result.autoIncrement,true)
  assert.equal(result.defaultType,'none')
  assert.equal(result.defaultValue,'')
  assert.equal(result.comment,"a'中\r\nGO")
  const [text]=hydrateSqlServerColumns(ddl('[value] nvarchar(64) COLLATE [Latin1_General_100_BIN2] NULL CONSTRAINT [DF_value] DEFAULT ((0))'),[col({defaultType:'null'})])
  assert.equal(text.collation,'Latin1_General_100_BIN2')
  assert.equal(text.defaultType,'custom')
  assert.equal(text.defaultValue,'((0))')
})
test('clearing an explicit collation resets to database_default while sparse stays present after NULL', () => {
  const original=col({collation:'Latin1_General_100_BIN2'})
  assert.deepEqual(run(original,{...original,collation:''},ddl('[value] nvarchar(64) COLLATE [Latin1_General_100_BIN2] SPARSE NULL')),[
    'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [value] nvarchar(64) COLLATE database_default NULL SPARSE;',
  ])
})

test('renames free names before new columns and safely handle swapped names', () => {
  const a=col({_id:'a',name:'a'}), b=col({_id:'b',name:'b'})
  const source=ddl('[a] nvarchar(64) NULL, [b] nvarchar(64) NULL')
  const sql=build({schema:'db',table:'items',origCols:[a],cols:[col({_id:'new',name:'a'}),{...a,name:'b'}],currentDdl:source})
  assert.match(sql[0],/sp_rename/)
  assert.match(sql[1],/ADD \[a\]/)
  const swapped=build({schema:'db',table:'items',origCols:[a,b],cols:[{...a,name:'b'},{...b,name:'a'}],currentDdl:source})
  assert.equal(swapped.length,4)
  assert.match(swapped[0],/sp_rename.*N'__dbterm_/)
  assert.match(swapped[1],/sp_rename.*N'__dbterm_/)
  assert.match(swapped[2],/N'b', N'COLUMN'/)
  assert.match(swapped[3],/N'a', N'COLUMN'/)
})

test('changing a collated string to a numeric type omits the now-invalid collation', () => {
  assert.deepEqual(run(col(),col({baseType:'INT',length:''})),[
    'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [value] INT NULL;',
  ])
})
test('an existing empty description is updated rather than added again', () => {
  const source=ddl('[value] nvarchar(64) NULL')+"\nEXEC sys.sp_addextendedproperty @name=N'MS_Description', @value=N'', @level2name=N'value';"
  const [original]=hydrateSqlServerColumns(source,[col()])
  const sql=run(original,{...original,comment:'new'},source)
  assert.match(sql[0],/sp_updateextendedproperty/)
})


const tableDescription = (value: string) => `DECLARE @dbterm_property_value sql_variant;
SET @dbterm_property_value = CONVERT(nvarchar(20), N'${value.replaceAll("'","''")}' COLLATE [Latin1_General_100_BIN2]) COLLATE [Latin1_General_100_BIN2];
EXEC sys.sp_addextendedproperty @name=N'MS_Description', @value=@dbterm_property_value, @level0type=N'SCHEMA', @level0name=N'dbo', @level1type=N'TABLE', @level1name=N'items';`
test('table descriptions hydrate from real SQL_VARIANT DDL independently of column descriptions', () => {
  const source=ddl('[value] nvarchar(64) NULL') + tableDescription("表'说明\r\nGO") + `
DECLARE @dbterm_property_value sql_variant;
SET @dbterm_property_value = CONVERT(nvarchar(20), N'列说明' COLLATE [Latin1_General_100_BIN2]) COLLATE [Latin1_General_100_BIN2];
EXEC sys.sp_addextendedproperty @name=N'MS_Description', @value=@dbterm_property_value, @level0type=N'SCHEMA', @level0name=N'dbo', @level1type=N'TABLE', @level1name=N'items', @level2type=N'COLUMN', @level2name=N'value';`
  assert.equal(hydrateSqlServerTableComment(source),"表'说明\r\nGO")
  assert.equal(hydrateSqlServerColumns(source,[col()])[0].comment,'列说明')
})
test('table description add/update/drop targets selected database and schema with escaped Unicode', () => {
  for(const [before,after,action,existing] of [
    ['',"表'中",'add',false],['old','new','update',true],['old','','drop',true],['','new','update',true],
  ] as const) {
    const sql=build({schema:'db]',ssSchema:"s'中",table:'t]',cols:[col()],origCols:[col()],currentDdl:ddl('[value] nvarchar(64) NULL')+(existing?tableDescription(before):''),comment:after,origComment:before})
    assert.equal(sql.length,1)
    assert.ok(sql[0].startsWith(`EXEC [db]]].sys.sp_${action}extendedproperty`))
    assert.ok(sql[0].includes("@level0name=N's''中'"))
    assert.ok(sql[0].includes("@level1name=N't]'"))
    assert.ok(!sql[0].includes('@level2'))
    if(after) assert.ok(sql[0].includes(`@value=N'${after.replaceAll("'","''")}'`))
  }
  assert.deepEqual(build({schema:'db',table:'items',cols:[col()],origCols:[col()],currentDdl:'',comment:'same',origComment:'same'}),[])
})
test('identity column edits reject unsupported types, NULL and DEFAULT while allowing compatible integer widening', () => {
  const original=col({baseType:'INT',length:'',nullable:false,autoIncrement:true})
  const source=ddl('[value] int IDENTITY(-12,7) NOT FOR REPLICATION NOT NULL')
  for(const patch of [{baseType:'VARCHAR',length:'20'},{baseType:'DECIMAL',length:'18,2'},{nullable:true},{defaultType:'zero' as const}]) {
    assert.throws(()=>run(original,{...original,...patch},source),/IDENTITY.*(?:类型|NULL|默认值)/)
  }
})

test('new identity columns use native IDENTITY syntax without DEFAULT or NULL', () => {
  const added=col({_id:'new',name:'id',baseType:'BIGINT',length:'',autoIncrement:true,nullable:false})
  assert.deepEqual(build({schema:'db',table:'items',cols:[col(),added],origCols:[col()],currentDdl:''}),[
    'ALTER TABLE [db].[dbo].[items] ADD [id] BIGINT IDENTITY(1,1) NOT NULL;',
  ])
  assert.throws(()=>build({schema:'db',table:'items',cols:[col(),{...added,defaultType:'zero'}],origCols:[col()],currentDdl:''}),/IDENTITY.*默认值/)
})


const primaryOptions='WITH (PAD_INDEX = ON, FILLFACTOR = 80, IGNORE_DUP_KEY = OFF, ALLOW_ROW_LOCKS = ON, ALLOW_PAGE_LOCKS = OFF) ON [fg]]中]'
const primaryDdl = (keys = '[b] DESC, [a] ASC') => ddl(`[a] int NOT NULL, [b] int NOT NULL, [c] int NULL, CONSTRAINT [PK_]]原] PRIMARY KEY NONCLUSTERED (${keys}) ${primaryOptions}`)
const intCol=(patch:Partial<SqlServerEditColumn>={}) => col({baseType:'INT',length:'',...patch})
test('primary key hydration uses exact composite keys from catalog DDL over summary flags', () => {
  const hydrated=hydrateSqlServerColumns(primaryDdl(),[intCol({_id:'a',name:'a'}),intCol({_id:'b',name:'b'}),intCol({_id:'c',name:'c',primaryKey:true})])
  assert.deepEqual(hydrated.map(c=>c.primaryKey),[true,true,false])
})
test('adding a primary key to existing nullable columns makes them NOT NULL before creating a named constraint', () => {
  const original=intCol()
  const sql=run(original,{...original,primaryKey:true},ddl('[value] int NULL'))
  assert.equal(sql.length,2)
  assert.equal(sql[0],'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [value] int NOT NULL;')
  assert.match(sql[1],/^ALTER TABLE \[db\].\[dbo\].\[items\] ADD CONSTRAINT \[PK_[^\]]+\] PRIMARY KEY NONCLUSTERED \(\[value\] ASC\);$/)
})
test('new primary key columns are NOT NULL and share one composite constraint', () => {
  const added=[intCol({_id:'a',name:'a',primaryKey:true}),intCol({_id:'b',name:'b',primaryKey:true})]
  const sql=build({schema:'db',ssSchema:"s'].中",table:'items',origCols:[intCol()],cols:[intCol(),...added],currentDdl:ddl('[value] int NULL')})
  assert.equal(sql.length,3)
  assert.ok(sql[0].endsWith('ADD [a] INT NOT NULL;'))
  assert.ok(sql[1].endsWith('ADD [b] INT NOT NULL;'))
  assert.match(sql[2],/PRIMARY KEY NONCLUSTERED \(\[a\] ASC, \[b\] ASC\);$/)
  assert.ok(sql.every(s=>s.includes("[s']].中]")))
})
test('primary key member changes retain constraint name, original retained-key order, DESC, storage and options', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false})
  const b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false})
  const c=intCol({_id:'c',name:'c'})
  const sql=build({schema:'db',table:'items',origCols:[a,b,c],cols:[{...c,primaryKey:true},b,{...a,primaryKey:false,nullable:true}],currentDdl:primaryDdl()})
  assert.equal(sql[0],'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_]]原];')
  assert.equal(sql[1],'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [c] int NOT NULL;')
  assert.equal(sql[2],'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [a] int NULL;')
  assert.equal(sql[3],`ALTER TABLE [db].[dbo].[items] ADD CONSTRAINT [PK_]]原] PRIMARY KEY NONCLUSTERED ([b] DESC, [c] ASC) ${primaryOptions};`)
})
test('removing all primary-key memberships only drops the named constraint without changing data or cascading', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false}), b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false})
  assert.deepEqual(build({schema:'db',table:'items',origCols:[a,b],cols:[{...a,primaryKey:false},{...b,primaryKey:false}],currentDdl:primaryDdl()}),[
    'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_]]原];',
  ])
})
test('deleting a primary-key column drops its key first and recreates surviving keys', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false}), b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false})
  const sql=build({schema:'db',table:'items',origCols:[a,b],cols:[b],currentDdl:primaryDdl()})
  assert.deepEqual(sql,[
    'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_]]原];',
    'ALTER TABLE [db].[dbo].[items] DROP COLUMN [a];',
    `ALTER TABLE [db].[dbo].[items] ADD CONSTRAINT [PK_]]原] PRIMARY KEY NONCLUSTERED ([b] DESC) ${primaryOptions};`,
  ])
})
test('changing the type of an unchanged primary member rebuilds its key and keeps disabled state', () => {
  const original=intCol({name:'a',nullable:false,primaryKey:true})
  const sql=run(original,{...original,baseType:'BIGINT'},primaryDdl('[a] DESC')+'\nALTER INDEX [PK_]]原] ON [db].[dbo].[items] DISABLE;')
  assert.deepEqual(sql,[
    'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_]]原];',
    'ALTER TABLE [db].[dbo].[items] ALTER COLUMN [a] BIGINT NOT NULL;',
    `ALTER TABLE [db].[dbo].[items] ADD CONSTRAINT [PK_]]原] PRIMARY KEY NONCLUSTERED ([a] DESC) ${primaryOptions};`,
    'ALTER INDEX [PK_]]原] ON [db].[dbo].[items] DISABLE;',
  ])
})
test('reordering columns or only renaming a primary member does not rebuild its index', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false}), b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false})
  assert.deepEqual(build({schema:'db',table:'items',origCols:[a,b],cols:[b,a],currentDdl:primaryDdl()}),[])
  const sql=build({schema:'db',table:'items',origCols:[a,b],cols:[b,{...a,name:'a]new'}],currentDdl:primaryDdl()})
  assert.equal(sql.length,1)
  assert.match(sql[0],/sp_rename/)
})
test('changing primary membership while renaming retains DESC on the original column identity', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false}), b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false})
  const sql=build({schema:'db',table:'items',origCols:[a,b],cols:[{...a,primaryKey:false},{...b,name:'b]new'}],currentDdl:primaryDdl()})
  assert.ok(sql[sql.length-1].includes('PRIMARY KEY NONCLUSTERED ([b]]new] DESC)'))
})
test('missing or unrecognized primary definitions fail specifically before emitting changes', () => {
  const original=intCol({primaryKey:true,nullable:false})
  assert.throws(()=>run(original,{...original,primaryKey:false},''),/主键.*(?:原始|完整).*定义|原始.*定义/)
  assert.throws(()=>run(original,{...original,primaryKey:false},ddl('[value] int NOT NULL, PRIMARY KEY ([value])')),/主键.*名称|主键.*完整/)
})

test('adding a member preserves existing clustered key order despite UI row order', () => {
  const a=intCol({_id:'a',name:'a',primaryKey:true,nullable:false}), b=intCol({_id:'b',name:'b',primaryKey:true,nullable:false}), c=intCol({_id:'c',name:'c'})
  const source=primaryDdl().replace('NONCLUSTERED','CLUSTERED')
  const sql=build({schema:'db',table:'items',origCols:[a,b,c],cols:[{...c,primaryKey:true},a,b],currentDdl:source})
  assert.equal(sql[0],'ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_]]原];')
  assert.equal(sql[sql.length-1],`ALTER TABLE [db].[dbo].[items] ADD CONSTRAINT [PK_]]原] PRIMARY KEY CLUSTERED ([b] DESC, [a] ASC, [c] ASC) ${primaryOptions};`)
})
test('removing a primary key does not remove its identity or change existing nonnull data', () => {
  const original=intCol({primaryKey:true,autoIncrement:true,nullable:false})
  const source=ddl(`[value] int IDENTITY(-12,7) NOT FOR REPLICATION NOT NULL, CONSTRAINT [PK_id] PRIMARY KEY CLUSTERED ([value] DESC) ${primaryOptions}`)
  assert.deepEqual(run(original,{...original,primaryKey:false},source),['ALTER TABLE [db].[dbo].[items] DROP CONSTRAINT [PK_id];'])
})
test('new membership on an existing identity uses PK without unnecessary ALTER COLUMN', () => {
  const original=intCol({autoIncrement:true,nullable:false})
  const sql=run(original,{...original,primaryKey:true},ddl('[value] int IDENTITY(-12,7) NOT FOR REPLICATION NOT NULL'))
  assert.equal(sql.length,1)
  assert.match(sql[0],/ADD CONSTRAINT .* PRIMARY KEY NONCLUSTERED \(\[value\] ASC\);$/)
})
test('primary key rebuild escapes constraint, key, filegroup and selected targets and keeps default constraints', () => {
  const original=intCol({_id:'a',name:"a']中",primaryKey:true,nullable:false,defaultType:'custom',defaultValue:'((0))'})
  const source=ddl("[a']]中] int NOT NULL CONSTRAINT [DF_]]原] DEFAULT ((0)), CONSTRAINT [PK_]]原] PRIMARY KEY CLUSTERED ([a']]中] DESC) "+primaryOptions)
  const sql=build({schema:'d]b',ssSchema:"s'中",table:'t]',cols:[{...original,baseType:'BIGINT'}],origCols:[original],currentDdl:source})
  assert.equal(sql[0],"ALTER TABLE [d]]b].[s'中].[t]]] DROP CONSTRAINT [PK_]]原];")
  assert.equal(sql[1],"ALTER TABLE [d]]b].[s'中].[t]]] DROP CONSTRAINT [DF_]]原];")
  assert.equal(sql[2],"ALTER TABLE [d]]b].[s'中].[t]]] ALTER COLUMN [a']]中] BIGINT NOT NULL;")
  assert.equal(sql[3],"ALTER TABLE [d]]b].[s'中].[t]]] ADD CONSTRAINT [DF_]]原] DEFAULT ((0)) FOR [a']]中];")
  assert.equal(sql[4],"ALTER TABLE [d]]b].[s'中].[t]]] ADD CONSTRAINT [PK_]]原] PRIMARY KEY CLUSTERED ([a']]中] DESC) "+primaryOptions+';')
  assert.ok(sql.every(s=>!s.includes('CASCADE')&&!s.includes('DELETE FROM')&&!s.includes('UPDATE ')))
})

test('primary index filtering uses exact catalog primary constraint name, including escaped custom names', async () => {
  const {sqlServerPrimaryKeyName} = await import('./sqlServerColumnEdit.ts')
  assert.equal(sqlServerPrimaryKeyName(primaryDdl()),'PK_]原')
  assert.equal(sqlServerPrimaryKeyName(ddl('[value] int NULL')),undefined)
  assert.equal(sqlServerPrimaryKeyName(''),undefined)
})
