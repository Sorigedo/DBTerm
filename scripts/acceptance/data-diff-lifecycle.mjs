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
const fixture = await mkdtemp(join(tmpdir(), 'dbterm-data-diff-'));
const entry = `import React from 'react';import{createRoot}from'react-dom/client';import Panel from'/src/components/DbTools/DataDiffPanel.tsx';import{useAppStore}from'/src/stores/appStore.ts';import'/src/index.css';useAppStore.setState({connections:[{id:'fixture',type:'mysql',name:'测试连接'}]});const root=createRoot(document.getElementById('root'));window.mount=()=>root.render(React.createElement(Panel,{connectionId:'fixture',connType:'mysql',schema:'fixture',onClose:()=>root.render(null)}));window.mount();`;
const html = '<html><body><div id="root"></div><script type="module" src="/__progress.tsx"></script></body></html>';
const server = await createServer({root, configFile:false, cacheDir:join(fixture,'cache'), plugins:[react(), {name:'isolated-data-diff', configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__progress'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__progress',html))}else next()})}, resolveId(id){if(id==='/__progress.tsx')return '\0progress.tsx'}, load(id){if(id==='\0progress.tsx')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();
 browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1100,height:850}});
 const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  let id=0;const callbacks=new Map(),listeners=new Map();window.tasks=[];window.copied=[];
  Object.defineProperty(navigator,'clipboard',{value:{writeText:async text=>window.copied.push(text)}});
  window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
  window.listenerCount=()=>listeners.size;
  window.progress=payload=>{for(const l of listeners.values())callbacks.get(l.handler)({event:l.event,payload,id:1})};
  window.finish=()=>window.tasks.at(-1).resolve({total_only_src:200,total_only_dst:1,total_mismatch:1,rows_scanned:100000,samples_only_src:Array.from({length:200},(_,i)=>({pk:String(i),src:{id:String(i),name:'源数据'+i},dst:{}})),samples_only_dst:[{pk:'999',src:{},dst:{id:'999',name:'目标数据'}}],samples_mismatch:[{pk:'300',src:{id:'300',name:null},dst:{id:'300',name:''}}],sample_capped:false,column_types:{id:'int',name:'text'},column_encodings:{}});
  window.__TAURI_INTERNALS__={transformCallback:fn=>{callbacks.set(++id,fn);return id},invoke:async(command,args={})=>{
   if(command==='list_schemas')return ['fixture'];
   if(command==='list_tables')return [{name:'source',isView:false},{name:'target',isView:false}];
   if(command==='table_columns')return [{name:'id',key:'PRI'},{name:'name',key:''}];
   if(command==='plugin:event|listen'){listeners.set(++id,args);return id}
   if(command==='plugin:event|unlisten'){listeners.delete(args.eventId);return}
   if(command==='db_diff_data')return new Promise((resolve,reject)=>window.tasks.push({args,resolve,reject}));
   throw Error('unexpected IPC '+command);
  }};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__progress');
 async function selectTables(){
  await page.getByRole('button',{name:'选择表',exact:true}).first().click();await page.getByRole('button',{name:'source',exact:true}).click();
  await page.getByRole('button',{name:'选择表',exact:true}).click();await page.getByRole('button',{name:'target',exact:true}).click();
  await page.getByRole('button',{name:'开始对比',exact:true}).waitFor();
 }
 await selectTables();
 const start=()=>page.getByRole('button',{name:'开始对比',exact:true}).click();
 await start();await page.waitForFunction(()=>window.tasks.length===1);
 assert.equal(await page.evaluate(()=>window.listenerCount()),1);
 await page.evaluate(()=>window.progress({scanned:5000,only_src:2,only_dst:1,mismatch:1}));
 await page.getByText('已扫描 5,000 行',{exact:false}).waitFor();
 const began=Date.now();await page.evaluate(()=>window.finish());await page.getByText('源数据199',{exact:false}).waitFor();
 const renderMs=Date.now()-began;assert.equal(await page.locator('tbody tr').count(),200);
 await page.getByRole('button',{name:'仅目标有',exact:false}).click();await page.getByText('目标数据',{exact:false}).waitFor();
 await page.getByRole('button',{name:'不一致',exact:false}).click();assert.ok((await page.locator('table').innerText()).includes('NULL'));
 await page.getByRole('button',{name:'复制差异 JSON',exact:true}).click();
 const copied=await page.evaluate(()=>JSON.parse(window.copied[0]));assert.equal(copied.result.rows_scanned,100000);assert.equal(copied.result.samples_mismatch[0].src.name,null);assert.equal(copied.result.samples_mismatch[0].dst.name,'');
 assert.equal(await page.evaluate(()=>window.listenerCount()),0);
 await start();await page.waitForFunction(()=>window.tasks.length===2);await page.keyboard.press('Escape');
 await page.evaluate(()=>window.finish());await page.waitForFunction(()=>window.listenerCount()===0);
 assert.equal(await page.locator('.cdlg-box').count(),0);
 await page.evaluate(()=>window.mount());await selectTables();await start();await page.waitForFunction(()=>window.tasks.length===3);
 await page.evaluate(()=>window.tasks.at(-1).reject('隔离数据库错误'));await page.getByText('隔离数据库错误',{exact:true}).waitFor();
 assert.equal(await page.evaluate(()=>window.listenerCount()),0);assert.deepEqual(errors,[]);
 console.log(JSON.stringify({ok:true,renderMs,rows:200,scanned:100000,checks:'real DataDiffPanel progress/results/tabs/NULL vs empty/JSON/close/late result/error/listener cleanup; mock IPC only'}));
} finally {await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
