// Real SSH panels; isolated browser storage and mocked IPC, no user connections.
import assert from 'node:assert/strict'
import {createServer} from 'vite'
import react from '@vitejs/plugin-react'
import {mkdtemp,rm} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright')
const entry="import React,{Profiler}from'react';import{createRoot}from'react-dom/client';import SshSidePanel from'/src/components/SshPanels/index.tsx';import{useAppStore}from'/src/stores/appStore.ts';import{useCommandHistoryStore}from'/src/stores/commandHistoryStore.ts';import'/src/index.css';window.app=useAppStore;window.historyStore=useCommandHistoryStore;window.commits=[];useAppStore.setState({connections:[],tabs:[],activeSshPanel:'files'});const root=createRoot(document.getElementById('root'));root.render(React.createElement(Profiler,{id:'ssh',onRender:(_,phase,duration)=>window.commits.push({phase,duration})},React.createElement(SshSidePanel,{sessionId:'fixture-connection',initialPath:'/isolated-fixture'})));window.unmount=()=>root.unmount();"
const plugin={name:'ssh-panel-subscriptions',resolveId(id){if(id==='/__ssh_subscriptions.tsx')return '\0ssh-subscriptions'},load(id){if(id==='\0ssh-subscriptions')return entry},configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url!=='/__ssh_subscriptions')return next();res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml(req.url,'<html><body><div id="root" style="height:700px;width:420px"></div><script type="module" src="/__ssh_subscriptions.tsx"></script></body></html>'))})}}
const cacheDir=await mkdtemp(join(tmpdir(),'dbterm-ssh-panel-cache-'))
const server=await createServer({root:process.cwd(),cacheDir,configFile:false,plugins:[react(),plugin],server:{host:'127.0.0.1',port:0}})
let browser
try{
 await server.listen()
 browser=await chromium.launch({headless:true,executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message))
 await page.addInitScript(()=>{
  window.ipcCalls=[];let next=1
  window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}}
  window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'isolated-fixture'},currentWebview:{label:'isolated-fixture'}},transformCallback(){return next++},unregisterCallback(){},async invoke(command,args={}){
   window.ipcCalls.push({command,args})
   if(command==='plugin:event|listen')return next++
   if(command==='plugin:event|unlisten')return
   if(command==='list_files')return Array.from({length:1000},(_,i)=>({name:'fixture-'+i+'.txt',path:'/isolated-fixture/fixture-'+i+'.txt',isDir:false,size:i,modified:'2026-12-01 12:00',permissions:'-rw-------'}))
   throw new Error('Unexpected IPC '+command)
  }}
 })
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__ssh_subscriptions')
 await page.waitForFunction(()=>document.querySelectorAll('.file-row').length===1000)
 await page.waitForTimeout(80)
 await page.evaluate(()=>{window.commits=[]})
 for(let i=0;i<15;i++){
  await page.evaluate(i=>window.app.setState({activeTabId:'unrelated-db-tab-'+i}),i)
  await page.evaluate(()=>new Promise(requestAnimationFrame))
 }
 const files=await page.evaluate(()=>({commits:window.commits.length,renderMs:window.commits.reduce((s,c)=>s+c.duration,0),reads:window.ipcCalls.filter(c=>c.command==='list_files').length}))
 await page.evaluate(()=>window.app.setState({activeSshPanel:'history'}))
 await page.waitForFunction(()=>!!document.querySelector('.cmd-search-input'))
 await page.evaluate(()=>{window.commits=[]})
 for(let i=0;i<10;i++){
  await page.evaluate(i=>window.historyStore.setState({auditUnrelatedVersion:i}),i)
  await page.evaluate(()=>new Promise(requestAnimationFrame))
 }
 const history=await page.evaluate(()=>({commits:window.commits.length,renderMs:window.commits.reduce((s,c)=>s+c.duration,0)}))
 await page.evaluate(()=>window.historyStore.getState().addCommand('printf isolated-fixture','fixture-connection'))
 await page.waitForFunction(()=>document.querySelector('.cmd-row__label')?.textContent.includes('printf isolated-fixture'))
 await page.locator('.ssh-panel__btn[data-tip="关闭"]').click()
 await page.waitForFunction(()=>!document.querySelector('.ssh-side-panel'))
 await page.evaluate(()=>window.unmount())
 assert.deepEqual(errors,[])
 console.log(JSON.stringify({files,history}))
 assert.equal(files.reads,1,'unrelated updates must not reload directory')
 assert.equal(files.commits,0,'unrelated DB/tab state must not rerender 1000 SSH file rows')
 assert.equal(history.commits,0,'unrelated history state must not rerender SSH history')
 console.log('PASS SSH panel subscriptions: unrelated state causes zero commits; relevant history updates and close still work.')
}finally{await browser?.close();await server.close();await rm(cacheDir,{recursive:true,force:true})}
