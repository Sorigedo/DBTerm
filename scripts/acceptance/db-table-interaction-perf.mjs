// Actual TableBrowser React interaction performance; disposable browser and synthetic IPC only.
import assert from 'node:assert/strict';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {performance} from 'node:perf_hooks';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const root=fileURLToPath(new URL('../../',import.meta.url));
const fixture=await mkdtemp(join(tmpdir(),'dbterm-table-perf-'));
const entry=`import React,{Profiler}from'react';import{createRoot}from'react-dom/client';import TableBrowser from'/src/components/DbTools/TableBrowser.tsx';import'/src/index.css';const root=createRoot(document.getElementById('grid'));window.commits=[];window.mount=()=>root.render(React.createElement(Profiler,{id:'table',onRender:(_,phase,ms)=>window.commits.push({phase,ms})},React.createElement(TableBrowser,{connectionId:'isolated-perf',connType:'mysql',schema:'synthetic',table:'sample',embedded:true,active:true})));window.unmount=()=>root.render(null);window.mount();`;
const html='<html><body><div id="grid" style="position:relative;height:760px"></div><script type="module" src="/__tableperf.tsx"></script></body></html>';
const server=await createServer({root,configFile:false,cacheDir:join(fixture,'vite'),plugins:[react(),{name:'tableperf',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__tableperf'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__tableperf',html))}else next()})},resolveId(id){if(id==='/__tableperf.tsx')return '\0tableperf'},load(id){if(id==='\0tableperf')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1440,height:900}});const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  localStorage.clear();window.calls=[];window.updateBatches=[];window.clipboard='';window.columns=['id','name',...Array.from({length:10},(_,i)=>'payload'+i)];
  window.dbRows=Array.from({length:20000},(_,i)=>[String(i+1),'row'+String(i+1).padStart(6,'0'),...Array.from({length:10},(_,j)=>'字段'+j+'_'+('测试文本'.repeat(16)))]);
  const result=rows=>({columns:window.columns,rows,rowsAffected:0,executionTimeMs:1});
  window.__TAURI_INTERNALS__={invoke:async(cmd,args={})=>{
   window.calls.push({cmd,sql:args.sql,at:performance.now()});
   if(cmd==='execute_query'){
    const sql=args.sql;
    if(sql.includes('information_schema.COLUMNS'))return result(window.columns.map((name,i)=>[name,i?'varchar(512)':'int',i?'':'PRI','','NO',null,'']));
    let rows=window.dbRows;
    const filter=sql.match(/`name` LIKE '%([^']*)%'/);if(filter)rows=rows.filter(r=>r[1].includes(filter[1]));
    if(sql.startsWith('SELECT COUNT'))return result([[String(rows.length)]]);
    if(sql.startsWith('SELECT *')){
     const sort=sql.match(/ORDER BY `([^`]+)` (ASC|DESC)/);if(sort){const ci=window.columns.indexOf(sort[1]);rows=[...rows].sort((a,b)=>a[ci].localeCompare(b[ci],undefined,{numeric:true})*(sort[2]==='DESC'?-1:1));}
     const [,limit,offset]=sql.match(/LIMIT (\d+) OFFSET (\d+)/)||[];if(!limit)throw Error('missing pagination '+sql);
     return result(rows.slice(Number(offset),Number(offset)+Number(limit)).map(r=>[...r]));
    }
    throw Error('unexpected SQL '+sql);
   }
   if(cmd==='update_cell'){const row=window.dbRows.find(r=>r[0]===args.pkValues[0]);row[window.columns.indexOf(args.column)]=args.newValue;return;}
   if(cmd==='update_cells'){window.updateBatches.push(args.changes.length);for(const change of args.changes){const row=window.dbRows.find(r=>r[0]===change.pkValues[0]);change.columns.forEach((column,i)=>row[window.columns.indexOf(column)]=change.values[i]);}return;}
   if(cmd==='plugin:clipboard-manager|write_text'){window.clipboard=args.text;return;}
   if(cmd==='db_insert_drafts'){for(const draft of args.rows){const row=[String(window.dbRows.length+1),'',...Array(10).fill('new')];draft.columns.forEach((col,i)=>row[window.columns.indexOf(col)]=draft.values[i]);window.dbRows.push(row)}return args.rows.length;}
   if(cmd==='db_delete_rows'){const ids=new Set(args.baseline.rows.map(r=>r[0]));window.dbRows=window.dbRows.filter(r=>!ids.has(r[0]));return ids.size;}
   if(cmd==='plugin:event|listen')return 1;if(cmd==='plugin:event|unlisten')return;throw Error('unexpected IPC '+cmd);
  }};
 });
 const cdp=await page.context().newCDPSession(page);await cdp.send('HeapProfiler.enable');
 const heap=async()=>{await cdp.send('HeapProfiler.collectGarbage');return (await cdp.send('Runtime.getHeapUsage')).usedSize};
 const metrics=[];
 const ready=()=>page.waitForFunction(()=>document.querySelector('tr[data-ri]')&&!document.querySelector('.tb-loading-overlay'));
 const measure=async(name,action,check)=>{
  const before=await page.evaluate(()=>({calls:window.calls.length,commits:window.commits.length}));const start=performance.now();await action();await check();await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
  const end=await page.evaluate(b=>({ipc:window.calls.slice(b.calls).map(c=>({cmd:c.cmd,sql:c.sql})),commits:window.commits.slice(b.commits),domRows:document.querySelectorAll('tr[data-ri]').length}),before);
  const expected=name.startsWith('filter-')||name==='clear-filter'?2:name.startsWith('multi-edit-commit-')?3:name.startsWith('edit-cell-')?2:name==='drag-selection'?0:name==='copy-selected-rows'?1:name.startsWith('insert-draft-')||name.startsWith('delete-row-')?3:1;assert.equal(end.ipc.length,expected,name+' IPC budget '+JSON.stringify(end.ipc));assert.ok(end.commits.length>0,name+' actually rendered');
  metrics.push({name,wallMs:+(performance.now()-start).toFixed(2),ipcCount:end.ipc.length,ipc:end.ipc,renderCommits:end.commits.length,renderMs:+end.commits.reduce((s,c)=>s+c.ms,0).toFixed(2),domRows:end.domRows});
 };
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__tableperf');await ready();await page.waitForFunction(()=>document.querySelector('th[data-tip*="主键"]'));const baseline=await heap();
 await measure('page-size-500',async()=>{await page.getByText('100 行/页',{exact:true}).click();await page.getByText('500 行/页',{exact:true}).click()},()=>page.waitForFunction(()=>window.calls.some(c=>c.sql?.includes('LIMIT 500'))&&!document.querySelector('.tb-loading-overlay')));
 const dragRows=page.locator('tr[data-ri]');const dragCount=11;const dragStart=await dragRows.first().locator('.tb-td--gutter').boundingBox();const dragEnd=await dragRows.nth(dragCount-1).locator('.tb-td--gutter').boundingBox();
 await measure('drag-selection',async()=>{await page.mouse.move(dragStart.x+4,dragStart.y+8);await page.mouse.down();await page.mouse.move(dragEnd.x+4,dragEnd.y+8,{steps:24});await page.mouse.up()},()=>page.waitForFunction(n=>document.querySelectorAll('tr[data-ri].tb-tr--selected').length===n,dragCount));
 await measure('copy-selected-rows',async()=>{await page.evaluate(()=>window.clipboard='');await page.locator('.tb-header__actions [data-tip^="复制选中行"]').click();await page.getByText('复制行（制表符）',{exact:true}).click()},()=>page.waitForFunction(()=>window.clipboard.includes('row000001')));
 for(let i=0;i<6;i++)await measure('next-page-'+i,()=>page.locator('.tb-pager__btn').nth(2).click(),()=>page.waitForFunction(n=>document.querySelector('.tb-pager__jump')?.value===String(n)&&!document.querySelector('.tb-loading-overlay'),i+2));
 await measure('first-page',()=>page.locator('.tb-pager__btn').first().click(),()=>page.waitForFunction(()=>document.querySelector('.tb-pager__jump')?.value==='1'&&!document.querySelector('.tb-loading-overlay')));
 for(let i=0;i<6;i++)await measure('sort-name-'+i,()=>page.locator('.tb-th-label').nth(1).click(),()=>page.waitForFunction(()=>!document.querySelector('.tb-loading-overlay')));
 await page.locator('.tb-filter-btn').nth(1).click();
 for(const value of ['row0001','row001','row01','row0002','row002','row02'])await measure('filter-'+value,()=>page.locator('.tb-filter-input').fill(value),()=>page.waitForFunction(v=>window.calls.some(c=>c.sql?.includes("LIKE '%"+v+"%'"))&&!document.querySelector('.tb-loading-overlay'),value));
 await measure('clear-filter',()=>page.locator('.tb-filter-clear').click(),()=>page.waitForFunction(()=>!document.querySelector('.tb-filter-badge')&&!document.querySelector('.tb-loading-overlay')));
 await page.locator('.tb-th-label').first().click();await page.waitForFunction(()=>window.calls.some(c=>c.sql?.includes('ORDER BY `id` ASC'))&&!document.querySelector('.tb-loading-overlay'));await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))));
 for(let i=0;i<5;i++)await measure('multi-edit-commit-'+i,async()=>{for(const [ri,value] of [[0,'edited-a-'+i],[1,'edited-b-'+i]]){const cell=page.locator('tr[data-ri]').nth(ri).locator('.tb-td').nth(2);await cell.dblclick();await page.locator('.tb-cell-input').fill(value);await page.locator('.tb-cell-input').press('Enter')}await page.getByRole('button',{name:'保存修改',exact:true}).click()},()=>page.waitForFunction(({value,count})=>window.dbRows.find(r=>r[0]==='1')?.[1]===value&&window.dbRows.find(r=>r[0]==='2')?.[1]==='edited-b-'+value.split('-').at(-1)&&window.updateBatches.length===count&&!document.querySelector('.tb-loading-overlay')&&!document.querySelector('.tb-cell-input'),{value:'edited-a-'+i,count:i+1}));
 for(let i=0;i<3;i++)await measure('insert-draft-'+i,async()=>{await page.locator('[data-tip="新增行"]').click();await page.locator('.tb-tr--draft input').nth(1).fill('inserted');await page.locator('[data-tip="提交新增"]').click()},()=>page.waitForFunction(()=>!document.querySelector('.tb-tr--draft')&&!document.querySelector('.tb-loading-overlay')));
 for(let i=0;i<3;i++)await measure('delete-row-'+i,async()=>{await page.locator('tr[data-ri]').first().locator('.tb-td').nth(2).click({button:'right'});await page.locator('.tb-row-ctx button.danger').click();await page.getByRole('button',{name:'确认删除',exact:true}).click()},()=>page.waitForFunction(()=>!document.querySelector('.tb-confirm')&&!document.querySelector('.tb-loading-overlay')));
 assert.equal(await page.evaluate(()=>window.dbRows.length),20000,'3 inserted and 3 deleted rows');assert.equal(await page.evaluate(()=>window.dbRows.filter(r=>r[1]==='inserted').length),3,'draft values preserved by IPC mock');assert.equal(await page.evaluate(()=>window.updateBatches.length),5,'each pair of edited cells is submitted by one batch');
 const loaded=await heap();await page.evaluate(()=>window.unmount());await page.waitForFunction(()=>!document.querySelector('.tb-table'));const beforeIdle=await page.evaluate(()=>window.calls.length);await page.waitForTimeout(700);assert.equal(await page.evaluate(()=>window.calls.length),beforeIdle,'unmount stops IPC');const released=await heap();const cycles=[];for(let i=0;i<5;i++){const count=await page.evaluate(()=>window.calls.length);await page.evaluate(()=>window.mount());await ready();assert.equal(await page.evaluate(()=>window.calls.length)-count,3,'mount queries metadata/count/page exactly once');await page.evaluate(()=>window.unmount());await page.waitForFunction(()=>!document.querySelector('.tb-table'));cycles.push(await heap())}const finalHeap=cycles.at(-1);assert.ok(finalHeap<baseline+10*1024*1024,'repeated unmount heap stays within 10MiB of baseline');
 assert.deepEqual(errors,[]);assert.ok(metrics.every(m=>m.domRows<=500),'page DOM bounded by selected page size');
 console.log(JSON.stringify({fixture:{rows:20000,columns:12,payloadCharactersPerCell:68,pageSize:500},metrics,heap:{baseline,loaded,released,delta:released-baseline,repeatUnmountHeaps:cycles,finalDelta:finalHeap-baseline},unmountedIdleIpc:0,pageErrors:errors},null,2));
 console.log('PASS actual React TableBrowser repeated paging/sorting/filtering/edit/insert/delete; isolated synthetic IPC; no backend throughput claim.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
