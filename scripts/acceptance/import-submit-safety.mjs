// Actual ImportDialog; temporary Chrome; deferred simulated writes, no database access.
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const root=fileURLToPath(new URL('../../',import.meta.url));
const fixture=await mkdtemp(join(tmpdir(),'dbterm-tree-target-'));
const entry="import React from 'react';import {createRoot} from 'react-dom/client';import ImportDialog from '/src/components/DbTools/ImportDialog.tsx';import '/src/index.css';createRoot(document.getElementById('root')).render(React.createElement(ImportDialog,{connectionId:'fixture',schema:'fixture_db',table:'fixture_table',columns:['id','value'],onClose:()=>{window.closedCount++},onDone:()=>{window.doneCount++}}));";
const html='<html><body><div id=root style="width:450px"></div><script type=module src=/__tree.tsx></script></body></html>';
const server=await createServer({root,configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'isolated-tree-target',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__tree'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__tree',html));}else next();});},resolveId(id){if(id==='/__tree.tsx')return '\0isolated-tree-target.tsx';},load(id){if(id==='\0isolated-tree-target.tsx')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();
 browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  window.calls=[];window.unexpected=[];window.closedCount=0;window.doneCount=0;window.callbacks={};window.listeners={};let nextCallback=1;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
  window.__TAURI_INTERNALS__={transformCallback:callback=>{const id=nextCallback++;window.callbacks[id]=callback;return id;},invoke:async(command,args={})=>{
   window.calls.push({command,args});
   if(command==='plugin:dialog|open')return '/isolated/import.csv';
   if(command==='plugin:event|listen'){window.listeners[args.event]=window.callbacks[args.handler];return 1;}
   if(command==='plugin:event|unlisten')return;
   if(command==='db_exec_sql_file')return await new Promise((resolve,reject)=>{window.completeSql=resolve;window.failSql=reject;});
   if(command==='read_delimited_file_header')return ['id','value'];
   if(command==='db_import_csv')return await new Promise((resolve,reject)=>{window.completeImport=resolve;window.failImport=reject;});
   window.unexpected.push(command);throw new Error('unexpected '+command);
  }};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__tree');
 await page.getByRole('button',{name:'数据文件',exact:false}).click();
 await page.getByRole('button',{name:'选择 CSV 文件',exact:true}).click();
 await page.waitForFunction(()=>document.querySelectorAll('.imp-map-table__src').length===2);
 await page.getByRole('button',{name:'开始导入',exact:true}).evaluate(el=>{el.click();el.click();});
 await page.waitForFunction(()=>typeof window.failImport==='function');
 await page.keyboard.press('Escape');
 await page.locator('.imp-overlay').dispatchEvent('mousedown');
 await page.locator('.imp-header__close').evaluate(el=>el.click());
 assert.equal(await page.evaluate(()=>window.closedCount),0,'pending write must keep the dialog open');
 assert.equal(await page.getByRole('button',{name:'SQL 文件',exact:false}).isDisabled(),true,'pending write must not switch to another operation');
 await page.evaluate(()=>window.failImport('导入提交未获确认，结果未知，请核对目标，禁止自动重试'));
 await page.waitForFunction(()=>document.querySelector('.imp-error')?.textContent.includes('结果未知'));
 assert.equal(await page.getByRole('button',{name:'开始导入',exact:true}).isDisabled(),true,'unknown result must require target review before resubmitting');
 assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='db_import_csv').length),1);
 await page.getByText('我已核对目标数据和执行结果，确认下一次导入不会重复写入',{exact:true}).click();
 assert.equal(await page.getByRole('button',{name:'开始导入',exact:true}).isEnabled(),true);
 await page.getByRole('button',{name:'开始导入',exact:true}).click();
 await page.waitForFunction(()=>window.calls.filter(c=>c.command==='db_import_csv').length===2);
 await page.evaluate(()=>window.completeImport({inserted:1,skipped:1,errors:['duplicate record']}));
 await page.waitForFunction(()=>window.doneCount===1);
 assert.equal(await page.getByRole('button',{name:'开始导入',exact:true}).isDisabled(),true,'partial success must not enable blind replay');
 assert.equal(await page.evaluate(()=>document.body.textContent.includes('查看后重试')),false);
 await page.getByRole('button',{name:'SQL 文件',exact:false}).click();
 await page.getByRole('button',{name:'选择 SQL 文件',exact:true}).click();
 await page.waitForFunction(()=>Array.from(document.querySelectorAll('button')).some(b=>b.textContent==='开始执行'&&!b.disabled));
 await page.getByRole('button',{name:'开始执行',exact:true}).evaluate(el=>{el.click();el.click();});
 await page.waitForFunction(()=>typeof window.failSql==='function',{},{timeout:5000}).catch(async e=>{console.log(JSON.stringify(await page.evaluate(()=>({calls:window.calls,error:document.querySelector('.imp-error')?.textContent}))));throw e;});
 await page.evaluate(()=>{
  const send=window.listeners.sql_file_progress;
  send({payload:{taskId:'another-import',current:999,total:1000,sql:'FOREIGN_SQL',error:'FOREIGN_ERROR'}});
  send({payload:{current:888,total:1000,sql:'LEGACY_SQL',error:'LEGACY_ERROR'}});
 });
 assert.equal(await page.locator('.imp-progress-info').count(),0,'unrelated and legacy progress must not update this import');
 await page.evaluate(()=>{
  const taskId=window.calls.find(c=>c.command==='db_exec_sql_file').args.taskId;
  if(!taskId)throw new Error('SQL import must carry taskId');
  window.listeners.sql_file_progress({payload:{taskId,current:100,total:200,sql:'OWN_SQL',error:null}});
 });
 await page.waitForFunction(()=>document.querySelector('.imp-progress-sql')?.textContent==='OWN_SQL');
 assert.equal(await page.locator('.imp-err-list').count(),0,'foreign errors must not contaminate this import');
 assert.equal(await page.getByRole('button',{name:'数据文件',exact:false}).isDisabled(),true);
 await page.keyboard.press('Escape');
 assert.equal(await page.evaluate(()=>window.closedCount),0);
 await page.evaluate(()=>window.failSql('连接中断，提交结果未知'));
 await page.waitForFunction(()=>document.querySelector('.imp-error')?.textContent.includes('结果未知'));
 assert.equal(await page.getByRole('button',{name:'开始执行',exact:true}).isDisabled(),true);
 assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='db_exec_sql_file').length),1);
 assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='plugin:event|unlisten').length),1);
 await page.getByText('我已核对数据库状态，确认下一次执行不会重复写入',{exact:true}).click();
 assert.equal(await page.getByRole('button',{name:'开始执行',exact:true}).isEnabled(),true);
 await page.getByRole('button',{name:'关闭',exact:true}).click();
 assert.equal(await page.evaluate(()=>window.closedCount),1);
 assert.deepEqual(errors,[]);assert.deepEqual(await page.evaluate(()=>window.unexpected),[]);
 console.log('PASS actual ImportDialog prevents pending closure, operation switching, and blind replay after unknown commit; simulated IPC only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
