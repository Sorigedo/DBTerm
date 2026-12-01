// Real Redis alert and deadlock archive components, disposable browser storage and deferred IPC.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-background-poll-'));
const entry="import React from'react';import{createRoot}from'react-dom/client';import Locks from'/src/components/DbTools/LockHistoryPanel.tsx';import Alerts from'/src/components/RedisBrowser/DbaPanel.tsx';import'/src/index.css';const root=createRoot(document.getElementById('root'));window.mountPanel=kind=>root.render(React.createElement(kind==='locks'?Locks:Alerts,{connectionId:'fixture',db:0,caps:0,connType:'mysql',embedded:true,onClose:()=>root.render(null)}));window.closePanel=()=>root.render(null);";
const html='<html><body><div id="root"></div><script type="module" src="/__background.tsx"></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'background-fixture',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__background'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__background',html))}else next()})},resolveId(id){if(id==='/__background.tsx')return '\0background'},load(id){if(id==='\0background')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;const reports=[];
try{
 await server.listen();browser=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 for(const kind of ['locks','alerts']){
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
 localStorage.setItem('redis-alert-cfg-fixture',JSON.stringify({enabled:true,memPct:85,hitRate:80,replLagBytes:1000}));window.calls=[];window.pending=[];window.intervals=new Map();window.clears=[];window.starts=[];let next=90000;const interval=window.setInterval.bind(window),clear=window.clearInterval.bind(window);
 window.setInterval=(fn,ms,...args)=>{if(ms===30000&&!new Error().stack.includes('/@vite/client')){window.starts.push(new Error().stack);window.intervals.set(++next,()=>fn(...args));return next}return interval(fn,ms,...args)};window.clearInterval=id=>{window.clears.push(id);window.intervals.delete(id);clear(id)};window.ticks=()=>{for(const fn of window.intervals.values())fn()};
 window.__TAURI_INTERNALS__={invoke:async(command,args)=>{if(command==='execute_query'&&args.sql!=='SHOW ENGINE INNODB STATUS')return {columns:[],rows:[]};if(command==='redis_inspect_report')return {items:[],score:100,version:'7',role:'master',uptimeSecs:1,usedMemoryHuman:'0',maxMemoryHuman:'0',totalKeys:0,markdown:''};window.calls.push({command,args});return new Promise((resolve,reject)=>window.pending.push({resolve,reject}))}};
 window.answer=fail=>{const p=window.pending.shift();if(fail)p.reject('fixture delay error');else p.resolve({columns:[],rows:[['','','LATEST DETECTED DEADLOCK\nfixture lock']],usedMemoryBytes:95,maxMemoryBytes:100,keyspaceHits:50,keyspaceMisses:50})};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__background');await page.waitForFunction(()=>typeof window.mountPanel==='function');await page.evaluate(kind=>window.mountPanel(kind),kind);
 if(kind==='locks'){await page.getByRole('button',{name:'死锁历史归档',exact:true}).click();await page.getByRole('button',{name:'开始采样(30s)',exact:true}).click()}
 await page.waitForFunction(()=>window.calls.length>=1&&window.intervals.size>0);await page.evaluate(()=>{for(let i=0;i<100;i++)window.ticks()});await page.waitForTimeout(50);const count=await page.evaluate(()=>window.calls.filter(c=>c.command==='redis_info_stats'||c.args?.sql==='SHOW ENGINE INNODB STATUS').length);reports.push({kind,pendingCalls:count});
 if(process.env.DBTERM_PROBE_ONLY!=='1'){
 assert.equal(count,1,kind+' slow sampling must not pile up');await page.evaluate(()=>window.answer(true));await page.waitForTimeout(30);await page.evaluate(()=>window.ticks());await page.waitForFunction(()=>window.calls.length===2);await page.evaluate(()=>window.answer(false));await page.waitForTimeout(40);
 if(kind==='locks')assert.ok(await page.evaluate(()=>localStorage.getItem('dbterm-deadlock-fixture')?.includes('fixture lock')),'deadlock archive remains persistent');
 await page.evaluate(()=>window.closePanel());await page.waitForFunction(()=>window.intervals.size===0);assert.deepEqual(errors,[]);
 }
 await page.close();
 }
 console.log(JSON.stringify(reports));console.log(process.env.DBTERM_PROBE_ONLY==='1'?'PROBE completed':'PASS background alert and deadlock polls, recovery, archive and cleanup');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
