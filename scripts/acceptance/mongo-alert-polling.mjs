// Actual exported hook; disposable browser, manually ticked timers, deferred IPC.
import assert from 'node:assert/strict'
import {createServer} from 'vite'
import react from '@vitejs/plugin-react'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright')
const fixture=await mkdtemp(join(tmpdir(),'dbterm-mongo-alert-'))
const entry="import React from'react';import{createRoot}from'react-dom/client';import{useMongoAlerts,loadAlertThresholds}from'/src/components/MongoBrowser/MongoAlertPanel.tsx';import{useToastStore}from'/src/stores/toastStore.ts';const root=createRoot(document.getElementById('root'));window.states=[];window.toasts=useToastStore;window.thresholds={...loadAlertThresholds('fixture'),enabled:true,intervalSec:10};function Hook({id,t}){useMongoAlerts(id,t,s=>window.states.push(s));return null}window.mount=(id='fixture',t=window.thresholds)=>root.render(React.createElement(Hook,{id,t}));window.close=()=>root.render(null);"
const server=await createServer({root:process.cwd(),cacheDir:join(fixture,'cache'),configFile:false,plugins:[react(),{name:'mongo-alert',resolveId(id){if(id==='/__mongo_alert.tsx')return '\0mongo-alert'},load(id){if(id==='\0mongo-alert')return entry},configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url!=='/__mongo_alert')return next();res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml(req.url,'<html><body><div id="root"></div><script type="module" src="/__mongo_alert.tsx"></script></body></html>'))})}}],server:{host:'127.0.0.1',port:0}})
let browser
try{
 await server.listen();browser=await chromium.launch({headless:true,executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message))
 await page.addInitScript(()=>{
  window.calls=[];window.pending=[];window.intervals=new Map();let id=90000
  const interval=window.setInterval.bind(window),clear=window.clearInterval.bind(window)
  window.setInterval=(fn,ms,...args)=>{if(ms===10000){window.intervals.set(++id,()=>fn(...args));return id}return interval(fn,ms,...args)}
  window.clearInterval=id=>{window.intervals.delete(id);clear(id)}
  window.tick=()=>{for(const fn of window.intervals.values())fn()}
  window.__TAURI_INTERNALS__={invoke:async(command,args)=>{window.calls.push({command,args});return new Promise((resolve,reject)=>window.pending.push({resolve,reject,command}))}}
  window.answer=(fail=false)=>{const p=window.pending.shift();if(fail)return p.reject('isolated network error');p.resolve(p.command==='mongo_server_status'?JSON.stringify({connections:{current:600},wiredTiger:{cache:{'pages read into cache':50,'pages requested from the cache':50}}}):p.command==='mongo_repl_set_status'?JSON.stringify({members:[{stateStr:'PRIMARY',optimeDate:{$date:{$numberLong:'100000'}}},{stateStr:'SECONDARY',optimeDate:{$date:{$numberLong:'60000'}}}]}):{windowHours:12})}
 })
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__mongo_alert')
 await page.waitForFunction(()=>!!window.mount);await page.evaluate(()=>window.mount())
 await page.waitForFunction(()=>window.calls.length===1)
 await page.evaluate(()=>{for(let i=0;i<100;i++)window.tick()})
 assert.equal(await page.evaluate(()=>window.calls.length),1,'100 ticks must not duplicate pending serverStatus')
 // Equal-value thresholds and callback identities must not restart polling.
 await page.evaluate(()=>window.mount('fixture',{...window.thresholds}));await page.waitForTimeout(30)
 assert.equal(await page.evaluate(()=>window.calls.length),1,'equal thresholds must retain pending check')
 const chain=async(failFirst=false)=>{
  await page.evaluate(fail=>window.answer(fail),failFirst);await page.waitForFunction(()=>window.pending.length===1&&window.pending[0].command==='mongo_repl_set_status')
  const n=await page.evaluate(()=>window.calls.length)
  await page.evaluate(()=>{for(let i=0;i<100;i++)window.tick()})
  assert.equal(await page.evaluate(()=>window.calls.length),n,'guard must cover replica read')
  await page.evaluate(()=>window.answer());await page.waitForFunction(()=>window.pending.length===1&&window.pending[0].command==='mongo_oplog_info')
  await page.evaluate(()=>{for(let i=0;i<100;i++)window.tick()})
  assert.equal(await page.evaluate(()=>window.calls.length),n+1,'guard must cover oplog read')
  await page.evaluate(()=>window.answer());await page.waitForTimeout(30)
 }
 await chain()
 assert.equal(await page.evaluate(()=>window.states.at(-1).alerts.length),4,'all threshold rules must still report')
 const toasts=await page.evaluate(()=>window.toasts.getState().toasts.length)
 assert.equal(toasts,4,'all four warning notifications remain')
 await page.evaluate(()=>window.tick());await page.waitForFunction(()=>window.pending.length===1)
 await chain(true)
 assert.equal(await page.evaluate(()=>window.states.length),2,'serverStatus failure still permits remaining metrics')
 await page.evaluate(()=>window.tick());await page.waitForFunction(()=>window.pending.length===1);await chain()
 assert.equal(await page.evaluate(()=>window.toasts.getState().toasts.length),toasts,'unchanged warnings stay deduplicated after recovery')
 for(const failedStage of ['mongo_repl_set_status','mongo_oplog_info']){
  await page.evaluate(()=>window.tick());await page.waitForFunction(()=>window.pending.length===1)
  for(const stage of ['mongo_server_status','mongo_repl_set_status','mongo_oplog_info']){
   await page.waitForFunction(stage=>window.pending[0]?.command===stage,stage)
   await page.evaluate(fail=>window.answer(fail),stage===failedStage)
  }
  await page.waitForTimeout(30)
 }
 assert.equal(await page.evaluate(()=>window.states.length),5,'later-stage failures must also finish and release the cycle')
 // Configuration change invalidates old result, but new config can check immediately.
 await page.evaluate(()=>window.tick());await page.waitForFunction(()=>window.pending.length===1)
 await page.evaluate(()=>window.mount('fixture-next',{...window.thresholds,connectionsWarn:700}))
 await page.waitForFunction(()=>window.pending.length===2)
 const before=await page.evaluate(()=>({calls:window.calls.length,states:window.states.length,toasts:window.toasts.getState().toasts.length}))
 await page.evaluate(()=>window.answer());await page.waitForTimeout(30)
 assert.equal(await page.evaluate(()=>window.calls.length),before.calls,'stale check must not start its next metric')
 assert.equal(await page.evaluate(()=>window.states.length),before.states,'stale check must not publish')
 assert.equal(await page.evaluate(()=>window.toasts.getState().toasts.length),before.toasts,'stale check must not notify')
 await page.evaluate(()=>window.close());await page.waitForFunction(()=>window.intervals.size===0)
 await page.evaluate(()=>{window.answer();window.tick()});await page.waitForTimeout(30)
 assert.equal(await page.evaluate(()=>window.calls.length),before.calls,'unmounted check must stop chain')
 assert.equal(await page.evaluate(()=>window.states.length),before.states,'unmounted check must not publish')
 assert.deepEqual(errors,[])
 console.log('PASS Mongo alerts: 100 ticks deduplicate complete three-read chain; equal config stable; failures recover; threshold/toast behavior preserved; changed connection/config and cleanup reject stale completions.')
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
