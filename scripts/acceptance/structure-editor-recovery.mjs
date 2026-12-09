import assert from 'node:assert/strict';
import {createServer} from 'vite';
import {fileURLToPath} from 'node:url';
const root=fileURLToPath(new URL('../../',import.meta.url));
const server=await createServer({root,configFile:false,optimizeDeps:{noDiscovery:true,include:[]},server:{middlewareMode:true}});
try {
 const {buildStructureEditStatements}=await server.ssrLoadModule('/src/components/DbTools/CreateTableWizard.tsx');
 const col={_id:'id',name:'id',baseType:'INT',length:'',unsigned:false,nullable:false,primaryKey:true,autoIncrement:false,defaultType:'none',defaultValue:'',comment:'',collation:''};
 const opts={connType:'mysql',schema:'db',table:'sample',comment:'',engine:'InnoDB',charset:'utf8mb4',collation:'',rowFormat:'DEFAULT',autoIncStart:'',cols:[col],origCols:[col],indexes:[],origIndexes:[],origEngine:'InnoDB',origCharset:'utf8mb4',origCollation:'',origRowFormat:'DEFAULT',origAutoIncStart:'',origComment:'',tableOptionsLoaded:true,currentDdl:'CREATE TABLE `sample` (`id` int NOT NULL, PRIMARY KEY (`id`))',fkeys:[],origFkeys:[],triggers:[],origTriggers:[]};
 assert.equal(typeof buildStructureEditStatements,'function','all visible editor tabs must contribute to executable statements');
 assert.deepEqual(buildStructureEditStatements(opts),[]);
 const fk={_id:'fk',name:'fk_parent',localCols:'id',refTable:'parent',refCols:'id',onDelete:'RESTRICT',onUpdate:'CASCADE'};
 const tr={_id:'tr',name:'audit',timing:'AFTER',event:'INSERT',body:"BEGIN SET @seen=1; SET @note='a;b'; END"};
 const statements=buildStructureEditStatements({...opts,fkeys:[fk],triggers:[tr]});
 assert.equal(statements.length,2);
 assert.match(statements[0].sql,/ADD CONSTRAINT `fk_parent` FOREIGN KEY/);
 assert.match(statements[1].sql,/CREATE TRIGGER.*audit/s);
 assert.ok(statements[1].sql.includes(tr.body),'trigger body remains one executable statement');
 const old={_id:'a',name:'idx_a',columns:'id',unique:false,method:'BTREE'};
 const second={...old,_id:'b',name:'idx_b'};
 assert.deepEqual(buildStructureEditStatements({...opts,indexes:[second,old],origIndexes:[old,second]}),[],'index list movement cannot rebuild database indexes');
 assert.throws(()=>buildStructureEditStatements({...opts,fkeys:[{...fk,refTable:''}]}),/引用表|外键/);
 const value={...col,_id:'v',name:'v',primaryKey:false};
 for (const ct of ['postgres','sqlServer']) {
  const ddl=ct==='postgres' ? 'CREATE TABLE "db"."sample" ("id" int, "v" int); CREATE INDEX "idx_v" ON "db"."sample" ("v");' : 'CREATE TABLE [db].[ops].[sample] ([id] int NOT NULL, [v] int NOT NULL); CREATE INDEX [idx_v] ON [db].[ops].[sample] ([v]);';
  const plan=buildStructureEditStatements({...opts,connType:ct,ssSchema:'ops',cols:[{...col,primaryKey:false}],origCols:[{...col,primaryKey:false},value],origIndexes:[{_id:'v',name:'idx_v',columns:'v',unique:false,method:'BTREE'}],currentDdl:ddl});
  const sql=plan.map(item=>item.sql).join('\n');
  assert.ok(sql.indexOf('DROP INDEX')<sql.indexOf('DROP COLUMN'),ct+' must drop dependent index before dropping its column: '+sql);
 }
 console.log('PASS actual structure editor: foreign keys, complete trigger statements, blank validation, list-order no-op.');
} finally {await server.close();}
