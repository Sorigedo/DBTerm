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
    if(args.sql.includes('information_schema.COLUMNS'))return result([['id','int','PRI','','NO',null,''],['name',window.fixtureType||'varchar(255)','','','YES',null,''],['updated_at','timestamp','','','NO',null,'on update CURRENT_TIMESTAMP']]);
    if(args.sql.startsWith('SELECT COUNT'))return result([[String(window.dbRows.length)]]);
    if(args.sql.startsWith('SELECT *')){window.reads++;window.queries.push(args.sql);if(window.failNextRead){window.failNextRead=false;throw Error('fixture readback failed');}return result(args.sql.includes('other')?[['9','other table','other timestamp']]:window.dbRows.map(r=>[...r]));}throw Error(args.sql);
   }
   if(cmd==='update_cells'){
    window.updates.push(args);
    if(window.holdUpdate)await new Promise(resolve=>window.releaseUpdate=resolve);
    for(const change of args.changes){
     const row=window.dbRows.find(r=>r[0]===change.pkValues[0]);
     if(!row)throw Error('missing fixture row');
     for(let i=0;i<change.columns.length;i++){
      const column=['id','name','updated_at'].indexOf(change.columns[i]);
      if(row[column]!==change.expectedValues[i])throw Error('stale fixture baseline');
      row[column]=change.values[i];
     }
     row[2]='new timestamp';
    }
    return;
   }
   if(cmd==='db_delete_rows'){
    for(const expected of args.baseline.rows){const actual=window.dbRows.find(r=>r[0]===expected[0]);if(JSON.stringify(actual)!==JSON.stringify(expected)){window.conflicts++;throw Error('记录已被其他会话修改');}}
    window.deleted.push(args);window.dbRows=[];return 1;
   }
   if(cmd==='plugin:event|listen')return 1;if(cmd==='plugin:event|unlisten')return;throw Error(cmd);
  }};
 });
 const url='http://127.0.0.1:'+server.httpServer.address().port+'/__grid';
 async function ready(){await page.goto(url);await page.waitForFunction(()=>document.querySelector('.tb-table tbody tr[data-ri]')&&!document.querySelector('.tb-loading-overlay'));}
 async function saveStaged(){const save=page.getByRole('button',{name:'保存修改',exact:true});await save.waitFor();await save.click();await save.waitFor({state:'hidden'});}
 async function askDelete(){await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).click({button:'right'});await page.locator('.tb-row-ctx button.danger').click();await page.getByRole('button',{name:'确认删除',exact:true}).click();}
 await ready();await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('after');await page.locator('.tb-cell-input').press('Enter');await page.waitForFunction(()=>!document.querySelector('.tb-cell-input'));
 await saveStaged();await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('new timestamp'));
 await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][2]),'new timestamp');assert.ok(await page.evaluate(()=>window.reads>=2));
 await ready();await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).click({button:'right'});await page.getByRole('button',{name:'置为 NULL',exact:false}).click();await saveStaged();await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('new timestamp'));await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][1]),null);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][2]),'new timestamp');
 await ready();await page.evaluate(()=>{window.dbRows[0][1]='changed elsewhere'});await askDelete();await page.waitForFunction(()=>window.conflicts===1);assert.equal(await page.evaluate(()=>window.dbRows.length),1);
 // 完整值编辑同样回读；刷新后的行索引不复用旧详情弹层。
 await ready();const nameCell=page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2);
 await nameCell.evaluate(cell=>{const value=cell.querySelector('.tb-cell-content')||cell;Object.defineProperty(value,'scrollWidth',{configurable:true,get:()=>value.clientWidth+100});});
 await nameCell.click();await page.locator('.tb-cell-detail').waitFor();await page.locator('[data-tip="编辑完整值"]').click();await page.locator('.tb-cell-detail__text').fill('detail after');await page.locator('.tb-cell-detail').getByRole('button',{name:'保存',exact:true}).click();
 assert.equal(await page.locator('.tb-cell-detail__text').inputValue(),'detail after');await page.locator('.tb-cell-detail [data-tip="关闭"]').click();await page.locator('.tb-cell-detail').waitFor({state:'hidden'});await saveStaged();await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('new timestamp'));await askDelete();await page.waitForFunction(()=>window.deleted.length===1);assert.equal(await page.evaluate(()=>window.deleted[0].baseline.rows[0][1]),'detail after');
 // 已提交但回读失败不能再显示“更新失败”，也不能拿旧快照继续删除。
 await ready();await page.evaluate(()=>window.failNextRead=true);await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('committed');await page.locator('.tb-cell-input').press('Enter');
 await page.getByRole('button',{name:'保存修改',exact:true}).click();
 await page.locator('.tb-error').filter({hasText:'fixture readback failed'}).waitFor();assert.equal(await page.evaluate(()=>window.dbRows[0][1]),'committed');assert.ok(await page.evaluate(()=>window.fixtureToasts().some(toast=>toast.message==='已保存修改，正在重新读取数据库结果')));
 assert.equal(await page.evaluate(()=>JSON.stringify(window.fixtureErrors()).includes('更新失败')),false);assert.equal(await page.evaluate(()=>window.deleted.length),0);
 // 保存等待返回时切表，旧请求完成后不得覆盖新表。
 await ready();await page.evaluate(()=>window.holdUpdate=true);await page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2).dblclick();await page.locator('.tb-cell-input').fill('delayed');await page.locator('.tb-cell-input').press('Enter');await page.getByRole('button',{name:'保存修改',exact:true}).click();await page.waitForFunction(()=>typeof window.releaseUpdate==='function');
 await page.evaluate(()=>window.renderTable('other'));await page.waitForTimeout(50);const readsBeforeRelease=await page.evaluate(()=>window.reads);
 await page.evaluate(()=>window.releaseUpdate());await page.waitForFunction(()=>document.querySelector('.tb-table')?.textContent.includes('other table')&&!document.querySelector('.tb-loading-overlay'));const readsAfterRelease=await page.evaluate(()=>window.reads);assert.ok(readsAfterRelease>=readsBeforeRelease);assert.ok(await page.locator('.tb-table').textContent().then(text=>text.includes('other table')));assert.deepEqual(errors,[]);
 // 由列类型决定选择器，覆盖已有值、空值、取消、精度保留和最终写入。
 for (const [type,initial,choice,expected] of [
   ['datetime(6)','2026-10-10 16:50:56.123456','07秒','2026-10-10 16:50:07.123456'],
   ['time','09:03:35','18时','18:03:35'],
   ['date','2024-02-01','2024-02-29','2024-02-29'],
   ['timestamp',null,'12分',null],
 ]) {
   await ready();
   await page.evaluate(([type,initial])=>{window.fixtureType=type;window.dbRows[0][1]=initial;window.renderTable('temporal')},[type,initial]);
   await page.waitForFunction(()=>window.reads>=2&&!document.querySelector('.tb-loading-overlay'));
   const cell=page.locator('.tb-table tbody tr[data-ri]').first().locator('.tb-td').nth(2);
   const popup=page.locator('.tb-temporal');
   await cell.dblclick();await popup.waitFor({timeout:3000});
   assert.equal(await popup.locator('.tb-calendar').count(),type==='time'?0:1);
   assert.equal(await popup.locator('.tb-clock input').count(),type==='date'?0:3);
   if(initial) assert.equal(await popup.locator('output').textContent(),initial);
   if(type==='datetime(6)'){
     const lists=popup.locator('.tb-clock-list');
     assert.deepEqual(await lists.evaluateAll(nodes=>nodes.map(el=>[el.children.length,el.offsetWidth-el.clientWidth])),[[24,0],[60,0],[60,0]]);
     const before=await lists.evaluateAll(nodes=>nodes.map(el=>el.scrollTop));
     await lists.nth(1).hover();
     await page.mouse.wheel(0,-160);
     await page.waitForFunction(top=>document.querySelectorAll('.tb-clock-list')[1].scrollTop<top,before[1]);
     const after=await lists.evaluateAll(nodes=>nodes.map(el=>el.scrollTop));
     assert.equal(after[0],before[0]);assert.equal(after[2],before[2]);
     for(const name of ['23时','59分','58秒'])await popup.getByRole('button',{name,exact:true}).click();
     assert.equal(await popup.locator('output').textContent(),'2026-10-10 23:59:58.123456');
     await popup.getByLabel('年份',{exact:true}).fill('2115');
     await popup.getByLabel('月份',{exact:true}).fill('02');
     await popup.getByRole('button',{name:'零点'}).click();
     assert.equal(await popup.locator('output').textContent(),'2115-02-10 00:00:00.000000');
     await popup.getByLabel('秒',{exact:true}).press('ArrowUp');
     assert.equal(await popup.locator('output').textContent(),'2115-02-10 00:00:01.000000');
   }
   if(type==='date')await popup.getByRole('button',{name:choice,exact:true}).click();
   else await popup.getByLabel(choice.slice(-1),{exact:true}).fill(choice.slice(0,2));
   await popup.getByRole('button',{name:'取消'}).click();
   await popup.waitFor({state:'hidden'});
   assert.equal(await page.evaluate(()=>window.updates.length),0);
   assert.equal(await page.getByRole('button',{name:'保存修改',exact:true}).count(),0);
   await cell.dblclick();
   await popup.getByRole('button',{name:choice,exact:true}).click();
   const picked=await popup.locator('output').textContent();
   if(expected)assert.equal(picked,expected);else assert.match(picked,/:12:/);
   if(type==='time')await page.keyboard.press('Enter');else await popup.getByRole('button',{name:'确定'}).click();
   await saveStaged();
   await page.waitForFunction(()=>window.updates.length>0,null,{timeout:3000});
   assert.deepEqual(await page.evaluate(()=>window.updates.map(u=>u.changes[0].values)),[[picked]]);
 }
 assert.deepEqual(errors,[]);
 console.log('PASS actual TableBrowser: inline/NULL/detail edits refresh generated values; readback failures retain committed writes; table-switch isolation and genuine conflict checks remain intact. Mocked IPC only.');
}finally{await browser?.close();await server.close();}
