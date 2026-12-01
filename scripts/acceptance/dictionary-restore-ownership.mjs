// Actual database dialogs; deferred simulated IPC only, no saved configurations or service access.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-dict-restore-'));
const entry="import React from'react';import{createRoot}from'react-dom/client';import Dict from'/src/components/DbTools/DataDictPanel.tsx';import Restore from'/src/components/DbTools/BackupRestorePanel.tsx';import Instance from'/src/components/DbTools/InstanceImportPanel.tsx';import'/src/index.css';const root=createRoot(document.getElementById('root'));window.mount=(kind,schema='one')=>root.render(React.createElement(kind==='dict'?Dict:kind==='restore'?Restore:Instance,{connectionId:'fixture',schema,onClose:()=>{window.closedCount++;root.render(null)}}));";
const html='<html><body><div id=root></div><script type=module src=/__ownership.tsx></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'dict-restore-ownership',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__ownership'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__ownership',html));}else next();});},resolveId(id){if(id==='/__ownership.tsx')return'\0ownership.tsx';},load(id){if(id==='\0ownership.tsx')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const failures=[];
 for(const scenario of ['cache-switch','stale-list','stale-table','stale-export','concurrent-cache','restore-success','restore-error','instance-progress']){
  const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.addInitScript(scenario=>{
   window.calls=[];window.replies=[];window.listReplies=[];window.closedCount=0;window.callbacks={};let callbackId=0;
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
   window.__TAURI_INTERNALS__={transformCallback:callback=>{window.callbacks[++callbackId]=callback;return callbackId},invoke:async(command,args={})=>{
    window.calls.push({command,args});
    if(command==='plugin:dialog|open')return'/isolated/fixture.sql';
    if(command==='plugin:dialog|save')return await new Promise(resolve=>{window.completeSave=resolve});
    if(command==='write_local_file')return;
    if(command==='plugin:event|listen'){window.progressCallback=window.callbacks[args.handler];return args.handler;}
    if(command==='plugin:event|unlisten')return;
    if(command==='list_tables'){
     if(scenario==='stale-list')return await new Promise((resolve,reject)=>window.listReplies.push({args,resolve,reject}));
     return(scenario==='concurrent-cache'?['alpha','beta']:['same_table']).map(name=>({name,isView:false}));
    }
    if(command==='db_data_dictionary')return await new Promise((resolve,reject)=>window.replies.push({args,resolve,reject}));
    if(command==='db_backup_integrity')return[];
    if(command==='db_exec_sql_file')return await new Promise((resolve,reject)=>{window.completeSql=resolve;window.failSql=reject});
    throw Error('unexpected IPC '+command);
   }};
   window.dict=(name,column)=>({name,comment:'',columns:[{name:column,dataType:'text',nullable:true,keyType:'',defaultVal:'',extra:'',comment:''}],indexes:[]});
  },scenario);
  try{
   await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__ownership');await page.waitForFunction(()=>window.mount);
   if(scenario==='cache-switch'){
    await page.evaluate(()=>window.mount('dict','one'));await page.getByText('same_table',{exact:true}).click();await page.waitForFunction(()=>window.replies.length===1);await page.evaluate(()=>window.replies[0].resolve([window.dict('same_table','column_one')]));await page.getByText('column_one',{exact:true}).waitFor();
    await page.evaluate(()=>window.mount('dict','two'));await page.waitForFunction(()=>window.calls.some(c=>c.command==='list_tables'&&c.args.schema==='two'));assert.equal(await page.getByText('column_one',{exact:true}).count(),0);await page.getByText('same_table',{exact:true}).click();await page.waitForFunction(()=>window.replies.length===2);await page.evaluate(()=>window.replies[1].resolve([window.dict('same_table','column_two')]));await page.getByText('column_two',{exact:true}).waitFor();
   }else if(scenario==='stale-list'){
    await page.evaluate(()=>window.mount('dict','one'));await page.waitForFunction(()=>window.listReplies.length===1);await page.evaluate(()=>window.mount('dict','two'));await page.waitForFunction(()=>window.listReplies.length===2);await page.evaluate(()=>window.listReplies[1].resolve([{name:'current_table',isView:false}]));await page.getByText('current_table',{exact:true}).waitFor();await page.evaluate(()=>window.listReplies[0].resolve([{name:'stale_table',isView:false}]));await page.waitForTimeout(50);assert.equal(await page.getByText('stale_table',{exact:true}).count(),0);
   }else if(scenario==='stale-table'){
    await page.evaluate(()=>window.mount('dict','one'));await page.getByText('same_table',{exact:true}).click();await page.waitForFunction(()=>window.replies.length===1);await page.evaluate(()=>window.mount('dict','two'));await page.waitForFunction(()=>window.calls.some(c=>c.command==='list_tables'&&c.args.schema==='two'));await page.getByText('same_table',{exact:true}).click();await page.waitForFunction(()=>window.replies.length===2);await page.evaluate(()=>window.replies[1].resolve([window.dict('same_table','current_column')]));await page.getByText('current_column',{exact:true}).waitFor();await page.evaluate(()=>window.replies[0].reject('STALE_DICTIONARY_ERROR'));await page.waitForTimeout(50);assert.equal(await page.getByText('current_column',{exact:true}).count(),1);assert.equal(await page.getByText('STALE_DICTIONARY_ERROR',{exact:true}).count(),0);
   }else if(scenario==='stale-export'){
    await page.evaluate(()=>window.mount('dict','one'));await page.getByText('same_table',{exact:true}).waitFor();await page.getByRole('button',{name:'Markdown',exact:true}).click();await page.waitForFunction(()=>window.replies.length===1);await page.evaluate(()=>window.mount('dict','two'));await page.waitForFunction(()=>window.calls.some(c=>c.command==='list_tables'&&c.args.schema==='two'));await page.getByText('same_table',{exact:true}).waitFor();await page.evaluate(()=>window.replies[0].resolve([window.dict('same_table','stale_export')]));await page.waitForTimeout(50);assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='plugin:dialog|save').length),0);
    await page.getByRole('button',{name:'Markdown',exact:true}).click();await page.waitForFunction(()=>window.replies.length===2);await page.evaluate(()=>window.replies[1].resolve([window.dict('same_table','current_export')]));await page.waitForFunction(()=>window.completeSave);await page.evaluate(()=>window.mount('dict','three'));await page.waitForFunction(()=>window.calls.some(c=>c.command==='list_tables'&&c.args.schema==='three'));await page.getByText('same_table',{exact:true}).waitFor();await page.evaluate(()=>window.completeSave('/isolated/export.md'));await page.waitForTimeout(70);assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='write_local_file').length),0);
   }else if(scenario==='concurrent-cache'){
    await page.evaluate(()=>window.mount('dict'));await page.getByText('alpha',{exact:true}).click();await page.waitForFunction(()=>window.replies.length===1);await page.getByPlaceholder('过滤表名...').fill('beta');await page.getByRole('button',{name:'Markdown',exact:true}).click();await page.waitForFunction(()=>window.replies.length===2);await page.evaluate(()=>window.replies[0].resolve([window.dict('alpha','column_alpha')]));await page.evaluate(()=>window.replies[1].resolve([window.dict('beta','column_beta')]));await page.waitForFunction(()=>window.completeSave);await page.evaluate(()=>window.completeSave('/isolated/beta.md'));await page.waitForFunction(()=>window.calls.some(c=>c.command==='write_local_file'));await page.getByPlaceholder('过滤表名...').fill('');await page.getByText('column_alpha',{exact:true}).waitFor();await page.getByText('alpha',{exact:true}).click();await page.getByText('alpha',{exact:true}).click();assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='db_data_dictionary'&&c.args.tables.includes('alpha')).length),1,'export merge must keep a concurrent lazy cache entry');
   }else if(scenario.startsWith('restore')){
    await page.evaluate(()=>window.mount('restore'));await page.getByRole('button',{name:'选择文件',exact:true}).click();await page.getByRole('checkbox').check();await page.getByRole('button',{name:'开始恢复',exact:false}).evaluate(el=>{el.click();el.click()});await page.waitForFunction(()=>window.completeSql);assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='db_exec_sql_file').length),1);await page.keyboard.press('Escape');await page.locator('.cdlg-overlay').dispatchEvent('mousedown');await page.locator('.dbt-header-btn').evaluate(el=>el.click());assert.equal(await page.evaluate(()=>window.closedCount),0);assert.equal(await page.locator('.cdlg-overlay').count(),1);
    if(scenario==='restore-error'){await page.evaluate(()=>window.failSql('数据库原生恢复失败'));await page.getByText('数据库原生恢复失败',{exact:true}).waitFor()}else{await page.evaluate(()=>window.completeSql({executed:7,failed:0,errors:[]}));await page.getByText('SQL 文件执行完成，共 7 条语句；请核对恢复结果',{exact:true}).waitFor()}
    await page.getByRole('button',{name:'关闭',exact:true}).click();assert.equal(await page.evaluate(()=>window.closedCount),1);assert.equal(await page.locator('.cdlg-overlay').count(),0);
   }else{
    await page.evaluate(()=>window.mount('instance'));await page.getByRole('button',{name:'选择文件',exact:true}).click();await page.getByRole('checkbox').check();await page.getByRole('button',{name:'开始导入',exact:false}).click();await page.waitForFunction(()=>window.completeSql&&window.progressCallback);await page.evaluate(()=>{window.progressCallback({payload:{taskId:'other',current:999,total:1000,sql:'foreign',error:'foreign'}});window.progressCallback({payload:{current:888,total:1000,sql:'legacy',error:null}})});await page.waitForTimeout(30);assert.equal((await page.locator('body').innerText()).includes('999'),false);assert.equal((await page.locator('body').innerText()).includes('888'),false);await page.evaluate(()=>{const taskId=window.calls.find(c=>c.command==='db_exec_sql_file').args.taskId;if(!taskId)throw Error('missing taskId');window.progressCallback({payload:{taskId,current:100,total:200,sql:'own',error:null}})});await page.getByText('语句 100 / 200（50%）',{exact:true}).waitFor();await page.evaluate(()=>window.completeSql({executed:200,failed:0,errors:[]}));await page.getByText('导入完成',{exact:true}).waitFor();assert.equal(await page.evaluate(()=>window.calls.filter(c=>c.command==='plugin:event|unlisten').length),1);
   }
   assert.deepEqual(errors,[]);
  }catch(error){failures.push({scenario,error:error.message})}finally{await page.close()}
 }
 assert.deepEqual(failures,[]);console.log('PASS actual dictionary context/cache/late reply/export ownership and concurrent merge; restore duplicate submit, pending result ownership and native errors; instance import task progress isolation. Simulated IPC only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
