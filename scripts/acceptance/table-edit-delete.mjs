// Actual component; simulated IPC and clipboard; disposable browser profile.
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const root=fileURLToPath(new URL('../../',import.meta.url));
const entry="import{attachScopedSelectAll}from'/src/utils/scopedSelectAll.ts';attachScopedSelectAll();import React from 'react';import {createRoot} from 'react-dom/client';import TableBrowser from '/src/components/DbTools/TableBrowser.tsx';import{useToastStore}from'/src/stores/toastStore.ts';import{useDbErrorStore}from'/src/stores/dbErrorStore.ts';import '/src/index.css';const root=createRoot(document.getElementById('grid'));window.fixtureToasts=()=>useToastStore.getState().toasts;window.fixtureErrors=()=>useDbErrorStore.getState().error;window.renderTable=(table='sample')=>root.render(React.createElement(TableBrowser,{connectionId:'isolated',connType:'mysql',schema:'fixture',table,embedded:true,active:true}));window.renderTable();";
const html='<html><body><div id=grid></div><script type=module src=/__grid.tsx></script></body></html>';
const server=await createServer({root,configFile:false,plugins:[react(),{name:'isolated-grid',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__grid'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__grid',html));}else next();});},resolveId(id){if(id==='/__grid.tsx')return '\0isolated-grid.tsx';},load(id){if(id==='\0isolated-grid.tsx')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();const errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.addInitScript(()=>{
  window.dbRows=[['6','before','old timestamp']];window.deleted=[];window.reads=0;window.conflicts=0;window.queries=[];window.updates=[];
  const result=rows=>({columns:['id','name','updated_at'],rows,rowsAffected:0,executionTimeMs:1});
  window.__TAURI_INTERNALS__={invoke:async(cmd,args={})=>{
   if(cmd==='execute_query'){
    if(args.sql.includes('information_schema.COLUMNS'))return result([['id','int','PRI','','NO',null,''],['name','varchar(255)','','','YES',null,''],['updated_at','timestamp','','','NO',null,'on update CURRENT_TIMESTAMP']]);
    if(args.sql.startsWith('SELECT COUNT'))return result([[String(window.dbRows.length)]]);
    if(args.sql.startsWith('SELECT *')){window.reads++;window.queries.push(args.sql);if(window.failNextRead){window.failNextRead=false;throw Error('fixture readback failed');}return result(args.sql.includes('other')?[['9','other table','other timestamp']]:window.dbRows.map(r=>[...r]));}throw Error(args.sql);
   }
   if(cmd==='update_cell'){window.updates.push(args);const row=window.dbRows.find(r=>r[0]===args.pkValues[0]);row[['id','name','updated_at'].indexOf(args.column)]=args.newValue;row[2]='new timestamp';if(window.holdUpdate)await new Promise(resolve=>window.releaseUpdate=resolve);return;}
   if(cmd==='db_delete_rows'){
    for(const expected of args.baseline.rows){const actual=window.dbRows.find(r=>r[0]===expected[0]);if(JSON.stringify(actual)!==JSON.stringify(expected)){window.conflicts++;throw Error('记录已被其他会话修改');}}
    window.deleted.push(args);window.dbRows=[];return 1;
   }
   if(cmd==='plugin:event|listen')return 1;if(cmd==='plugin:event|unlisten')return;throw Error(cmd);
  }};
 });
 const url='http://127.0.0.1:'+server.httpServer.address().port+'/__grid';
 async function ready(){await page.goto(url);await page.waitForFunction(()=>document.querySelector('.tb-table tbody tr[data-ri]')&&!document.querySelector('.tb-loading-overlay'));}
 async function askDelete(){await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).click({button:'right'});await page.locator('.tb-row-ctx button.danger').click();await page.getByRole('button',{name:'确认删除',exact:true}).click();}
 await ready();await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('after');await page.locator('.tb-cell-input').press('Enter');await page.waitForFunction(()=>!document.querySelector('.tb-cell-input'));
 await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][2]),'new timestamp');assert.ok(await page.evaluate(()=>window.reads>=2));
 await ready();await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).click({button:'right'});await page.getByRole('button',{name:'置为 NULL',exact:false}).click();await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('new timestamp'));await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][1]),null);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][2]),'new timestamp');
 await ready();await page.evaluate(()=>{window.dbRows[0][1]='changed elsewhere'});await askDelete();await page.waitForFunction(()=>window.conflicts===1);assert.equal(await page.evaluate(()=>window.dbRows.length),1);
 // 完整值编辑同样回读；刷新后的行索引不复用旧详情弹层。
 await ready();const nameCell=page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2);
 await nameCell.evaluate(cell=>{const value=cell.querySelector('.tb-cell-content')||cell;Object.defineProperty(value,'scrollWidth',{configurable:true,get:()=>value.clientWidth+100});});
 await nameCell.click();await page.locator('.tb-cell-detail').waitFor();await page.locator('[data-tip="编辑完整值"]').click();await page.locator('.tb-cell-detail__text').fill('detail after');await page.locator('.tb-cell-detail').getByRole('button',{name:'保存',exact:true}).click();
 await page.locator('.tb-cell-detail').waitFor({state:'hidden'});await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('new timestamp'));await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][1]),'detail after');
 // 已提交但回读失败不能再显示“更新失败”，也不能拿旧快照继续删除。
 await ready();await page.evaluate(()=>window.failNextRead=true);await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('committed');await page.locator('.tb-cell-input').press('Enter');
 await page.locator('.tb-error').filter({hasText:'fixture readback failed'}).waitFor();assert.equal(await page.evaluate(()=>window.dbRows[0][1]),'committed');assert.ok(await page.evaluate(()=>window.fixtureToasts().some(toast=>toast.message==='已更新单元格')));
 assert.equal(await page.evaluate(()=>JSON.stringify(window.fixtureErrors()).includes('更新失败')),false);assert.equal(await page.evaluate(()=>window.deleted.length),0);
 // 保存等待返回时切表，旧请求完成后不得覆盖新表。
 await ready();await page.evaluate(()=>window.holdUpdate=true);await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('delayed');await page.locator('.tb-cell-input').press('Enter');await page.waitForFunction(()=>typeof window.releaseUpdate==='function');
 await page.evaluate(()=>window.renderTable('other'));await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('other table'));const readsBeforeRelease=await page.evaluate(()=>window.reads);
 await page.evaluate(async()=>{window.releaseUpdate();await new Promise(resolve=>setTimeout(resolve,100));});assert.equal(await page.evaluate(()=>window.reads),readsBeforeRelease);assert.ok(await page.locator('.tb-table').textContent().then(text=>text.includes('other table')));assert.deepEqual(errors,[]);
 console.log('PASS actual TableBrowser: inline/NULL/detail edits refresh generated values; readback failures retain committed writes; table-switch isolation and genuine conflict checks remain intact. Mocked IPC only.');
}finally{await browser?.close();await server.close();}
