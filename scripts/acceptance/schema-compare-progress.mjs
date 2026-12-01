// Actual comparison panel with isolated in-memory IPC; never reads saved connections.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
const {chromium} = await import(process.env.DBTERM_PLAYWRIGHT_MODULE || 'playwright');
const root = fileURLToPath(new URL('../../', import.meta.url));
const fixture = await mkdtemp(join(tmpdir(), 'dbterm-schema-progress-'));
const entry = `import React from 'react';import{createRoot}from'react-dom/client';import Panel from'/src/components/DbTools/StructureDiffPanel.tsx';import{useAppStore}from'/src/stores/appStore.ts';import'/src/index.css';useAppStore.setState({connections:[{id:'fixture',type:'mysql',name:'测试连接'}]});const root=createRoot(document.getElementById('root'));window.mount=()=>root.render(React.createElement(Panel,{connectionId:'fixture',schema:'fixture',table:'',onClose:()=>root.render(null)}));window.mount();`;
const html = '<html><body><div id="root"></div><script type="module" src="/__progress.tsx"></script></body></html>';
const server = await createServer({root, configFile:false, cacheDir:join(fixture,'cache'), plugins:[react(), {name:'isolated-progress', configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__progress'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__progress',html))}else next()})}, resolveId(id){if(id==='/__progress.tsx')return '\0progress.tsx'}, load(id){if(id==='\0progress.tsx')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();
 browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1100,height:850}});
 const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  let id=0;const callbacks=new Map(),listeners=new Map();window.calls=[];window.removals=[];window.tasks=[];
  window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
  window.emitProgress=(payload,event=window.tasks.at(-1)?.event)=>{for(const l of listeners.values())if(l.event===event)callbacks.get(l.handler)({event,payload,id:1})};
  window.listenerCount=()=>listeners.size;
  window.finish=(error)=>{const t=window.tasks.at(-1);if(error)t.reject(error);else t.resolve({databaseDefinition:{identical:true,sourceDdl:'',targetDdl:''},missingTables:[],extraTables:[],changedTables:[],uncomparableTables:[],comparedTables:113,comparisonScope:'普通表',alterSql:'',dangerDrops:[]})};
  window.__TAURI_INTERNALS__={transformCallback:fn=>{callbacks.set(++id,fn);return id},invoke:async(command,args={})=>{
   window.calls.push({command,args});
   if(command==='list_schemas')return ['fixture','other'];
   if(command==='list_tables')return [];
   if(command==='plugin:event|listen'){listeners.set(++id,args);return id}
   if(command==='plugin:event|unlisten'){if(!listeners.delete(args.eventId))throw Error('duplicate listener cleanup');window.removals.push(args.eventId);return}
   if(command==='db_diff_schema_snapshot'){const event='schema_compare_progress_'+args.taskId;if(![...listeners.values()].some(l=>l.event===event))throw Error('missing subscription before invoke');return new Promise((resolve,reject)=>window.tasks.push({event,resolve,reject}))}
   throw Error('unexpected IPC '+command);
  }};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__progress');
 const start=()=>page.getByRole('button',{name:'对比整个 Schema',exact:true}).click();
 await start();await page.waitForFunction(()=>window.tasks.length===1);
 const status=page.getByRole('status');await status.waitFor();
 await page.evaluate(()=>window.emitProgress({stage:'source',completed:5,total:113,table:'orders'}));
 await page.waitForFunction(()=>document.querySelector('[role=status]')?.textContent.includes('5/113'));
 assert.match(await status.innerText(),/读取源库结构/);assert.ok((await status.innerText()).includes('5/113'));assert.match(await status.innerText(),/当前表：orders/);
 assert.equal(await status.locator('progress').getAttribute('value'),'5');
 await page.evaluate(()=>window.emitProgress({stage:'target',completed:99,total:113,table:'wrong'},'other-task'));
 assert.doesNotMatch(await status.innerText(),/wrong/);
 for(const stage of ['target','compare','verify']){await page.evaluate(stage=>window.emitProgress({stage,completed:113,total:113,table:''}),stage);await page.waitForFunction(()=>document.querySelector('progress')?.value===113)}
 await page.waitForFunction(()=>/已用时 [1-9]/.test(document.querySelector('[role=status]')?.textContent||''));
 await page.getByTitle('收起到右下角，稍后可恢复').click();await page.getByRole('button',{name:'恢复结构对比'}).click();assert.equal(await status.count(),1);
 await page.evaluate(()=>window.emitProgress({stage:'target',completed:5,total:113,table:'orders'}));
 await page.waitForFunction(()=>document.querySelector('[role=status]')?.textContent.includes('5/113'));
 await page.waitForTimeout(400); // Wait for the existing modal entrance animation before capturing.
 await page.screenshot({path:join(root,'docs/continuation-2026-11-30/schema-progress.png')});
 await page.evaluate(()=>window.finish());await page.getByRole('button',{name:'对比整个 Schema',exact:true}).waitFor();
 await page.waitForFunction(()=>window.listenerCount()===0);assert.equal(await status.count(),0);assert.match(await page.locator('.cdlg-box').innerText(),/113 张同名表/);
 await start();await page.waitForFunction(()=>window.tasks.length===2);assert.equal(await page.evaluate(()=>new Set(window.tasks.map(t=>t.event)).size),2);
 await page.evaluate(()=>window.emitProgress({stage:'source',completed:0,total:0,table:''}));assert.equal(await status.locator('progress').count(),0);
 await page.evaluate(()=>window.finish('测试读取失败'));await page.waitForFunction(()=>window.listenerCount()===0);await page.getByText('测试读取失败',{exact:true}).waitFor();assert.equal(await status.count(),0);
 await start();await page.waitForFunction(()=>window.tasks.length===3);await page.getByTitle('关闭',{exact:true}).click();await page.waitForFunction(()=>window.listenerCount()===0);
 await page.evaluate(()=>{window.emitProgress({stage:'source',completed:5,total:113,table:'stale'});window.finish()});
 await page.waitForTimeout(100);assert.equal(await page.locator('.cdlg-box').count(),0);assert.deepEqual(errors,[]);
 assert.equal(await page.evaluate(()=>window.removals.length),3);
 console.log('PASS: real panel progress 5/113, stages, timer, task isolation, empty schema, minimize/restore, success/error cleanup, close and stale results.');
} finally {await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
