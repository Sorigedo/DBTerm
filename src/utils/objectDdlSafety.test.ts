import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { objectEditSql, preserveObjectDdl, objectSaveSql } from './objectDdlSafety.ts'
test('object editor preserves full header security qualifiers body and literal text', () => {
  const raw = "CREATE ALGORITHM=MERGE DEFINER=`owner`@`%` SQL SECURITY DEFINER VIEW `a`.`v` AS SELECT '`a`.keep /*x*/' FROM `a`.`table`"
  assert.equal(preserveObjectDdl(raw), raw)
})
test('existing object editor tabs put the object name first so duplicate object tabs are distinguishable', () => {
  const loader = readFileSync(new URL('./objectEditor.ts', import.meta.url), 'utf8')
  assert.match(loader, /title: `\$\{name\} - 编辑\$\{OBJ_LABEL\[objType\]\}`/)
})
test('new object saves preserve the edited CREATE definition', () => {
  const routine = 'CREATE DEFINER=`o`@`%` PROCEDURE `p`() BEGIN SELECT 1; END'
  assert.equal(objectSaveSql(routine), routine)
  assert.equal(objectSaveSql('CREATE VIEW v AS SELECT broken'), 'CREATE VIEW v AS SELECT broken')
})
test('existing objects use dialect replacement syntax', () => {
  assert.equal(objectEditSql('CREATE VIEW `v` AS SELECT 1', 'mysql', 'view'), 'CREATE OR REPLACE VIEW `v` AS SELECT 1')
  assert.equal(objectEditSql('CREATE ALGORITHM=UNDEFINED DEFINER=`u`@`%` SQL SECURITY DEFINER VIEW `d`.`v` AS SELECT 1', 'mysql', 'view'), 'CREATE OR REPLACE ALGORITHM=UNDEFINED DEFINER=`u`@`%` SQL SECURITY DEFINER VIEW `d`.`v` AS SELECT 1')
  assert.equal(objectEditSql('SET ANSI_NULLS ON\nGO\nCREATE FUNCTION [dbo].[f]() RETURNS int AS BEGIN RETURN 1 END', 'sqlServer', 'function'), 'SET ANSI_NULLS ON\nGO\nALTER FUNCTION [dbo].[f]() RETURNS int AS BEGIN RETURN 1 END')
  assert.equal(objectEditSql('CREATE OR REPLACE PROCEDURE p() BEGIN SELECT 1; END', 'mysql', 'procedure'), 'CREATE OR REPLACE PROCEDURE p() BEGIN SELECT 1; END')
})
test('object save invokes only the edited SQL without automatic routine or view deletion', () => {
  const source = readFileSync(new URL('../components/SqlEditor/ObjectEditor.tsx', import.meta.url), 'utf8')
  const save = source.slice(source.indexOf('const handleSave ='), source.indexOf('// 注册保存句柄'))
assert.ok(save.includes('const execSql = objectSaveSql(editSql)'))
assert.match(save, /sql: execSql/)
assert.match(save, /db_drop_routine/)
  const loader = readFileSync(new URL('./objectEditor.ts', import.meta.url), 'utf8')
  assert.ok(loader.includes('return preserveObjectDdl(raw)'))
})
