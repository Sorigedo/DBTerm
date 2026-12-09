// Actual structure editor generator, no desktop or database access.
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import {createServer} from 'vite';
const root=fileURLToPath(new URL('../../',import.meta.url));
const server=await createServer({root,optimizeDeps:{noDiscovery:true,include:[]},server:{middlewareMode:true}});
try {
 const {buildAlterSql}=await server.ssrLoadModule('/src/components/DbTools/CreateTableWizard.tsx');
 const original={_id:'v',name:'old',baseType:'NVARCHAR',length:'128',unsigned:false,nullable:true,primaryKey:false,autoIncrement:false,defaultType:'custom',defaultValue:"(N'原值')",comment:'',collation:''};
 const options={connType:'sqlServer',schema:'selected_db',ssSchema:"ops'.]中文",table:'same',comment:'',engine:'',charset:'',collation:'',rowFormat:'',autoIncStart:'',cols:[{...original,name:'renamed'}],origCols:[original],indexes:[],origIndexes:[],origEngine:'',origCharset:'',origCollation:'',origRowFormat:'',origAutoIncStart:'',origComment:'',tableOptionsLoaded:false,currentDdl:"CREATE TABLE [ops'.]]中文].[same] ([old] nvarchar(128) NULL CONSTRAINT [DF_old] DEFAULT (N'原值'));"};
 assert.equal(buildAlterSql(options),"EXEC [selected_db].sys.sp_rename N'[ops''.]]中文].[same].[old]', N'renamed', N'COLUMN';",'rename must preserve selected schema and original attributes');
 assert.ok(buildAlterSql({...options,cols:[{...original}]}).startsWith('--'));
 const added={...original,_id:'new',name:'extra',defaultType:'empty',defaultValue:''};
 assert.match(buildAlterSql({...options,cols:[original,added]}),/^ALTER TABLE \[selected_db\].\[ops'\.\]\]中文\].\[same\] ADD \[extra\] NVARCHAR\(128\) NULL CONSTRAINT \[DF_same_extra_[a-f0-9]+\] DEFAULT N'';$/,'adding a field must use SQL Server ADD syntax and a named default constraint');
 for(const patch of [{baseType:'VARCHAR'},{length:'256'},{nullable:false},{defaultValue:'changed'},{comment:"说明'中"}]){
  const sql=buildAlterSql({...options,cols:[{...original,...patch}]});
  assert.ok(!sql.startsWith('--'),'ordinary SQL Server attributes must remain editable: '+JSON.stringify(patch)+' => '+sql);
  assert.ok(!sql.includes(' TYPE ')&&!sql.includes(' SET NOT NULL'),'SQL Server must use native ALTER COLUMN syntax');
 }
 for(const [patch,reason] of [[{autoIncrement:true},'IDENTITY']]){
  const sql=buildAlterSql({...options,cols:[{...original,...patch}]});
  assert.ok(sql.startsWith('--')&&sql.includes(reason),'unsupported operation needs a precise explanation: '+sql);
 }
 const primarySql=buildAlterSql({...options,cols:[{...original,primaryKey:true,nullable:false}]});
 assert.match(primarySql,/ADD CONSTRAINT \[PK_.* PRIMARY KEY NONCLUSTERED \(\[old\] ASC\)/);
 assert.ok(buildAlterSql({...options,currentDdl:'',cols:[{...original,length:'256'}]}).includes('原始完整定义'));
 assert.equal(buildAlterSql({...options,cols:[original],indexes:[{_id:'idx',name:'ix_old',columns:'old',unique:false,method:'BTREE'}]}),"CREATE INDEX [ix_old] ON [selected_db].[ops'.]]中文].[same] ([old]);",'new index must target selected schema');
 console.log('PASS actual SQL Server structure editor rename: selected database/schema, quoted identifiers and native type/null/default/comment edits, named constraints and precise unsupported-operation errors; no service execution.');
}finally{await server.close();}
