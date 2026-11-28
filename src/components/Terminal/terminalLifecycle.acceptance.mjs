// Actual Terminal/xterm; mocked Tauri IPC, no user connections or credentials.
import assert from 'node:assert/strict';
import { createServer } from 'vite';
import react from '@vitejs/plugin-react';
import { fileURLToPath } from 'node:url';
const { chromium } = await import(process.env.DBTERM_PLAYWRIGHT_MODULE || 'playwright');
const root = fileURLToPath(new URL('../../../', import.meta.url));
const entry = "import{attachScopedSelectAll}from'/src/utils/scopedSelectAll.ts';attachScopedSelectAll();import React from 'react';import{createRoot}from'react-dom/client';import Terminal from '/src/components/Terminal/index.tsx';import{useAppStore}from'/src/stores/appStore.ts';import{markDetaching}from'/src/utils/adopt.ts';import'/src/index.css';useAppStore.setState({connections:[{id:'fixture-conn',type:'ssh',name:'isolated',host:'127.0.0.1',useSsl:false,createdAt:0,updatedAt:0}]});let root;window.mountTerminal=()=>{root=createRoot(document.getElementById('root'));root.render(React.createElement(Terminal,{sessionId:'fixture-tab',connectionId:'fixture-conn',connType:'ssh',active:true}))};window.closeTerminal=(detach=false)=>{if(detach)markDetaching('fixture-tab');root.unmount()};";
const html='<html><body><div id="root" style="width:900px;height:600px"></div><script type="module" src="/__terminal_lifecycle.tsx"></script></body></html>';
const plugin={name:'terminal-lifecycle',resolveId(id){if(id==='/__terminal_lifecycle.tsx')return '\0terminal-lifecycle.tsx'},load(id){if(id==='\0terminal-lifecycle.tsx')return entry},configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__terminal_lifecycle'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__terminal_lifecycle',html))}else next()})}};
const server=await createServer({root,configFile:false,plugins:[react(),plugin],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();
 browser=await chromium.launch({headless:true,executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'});
 const run=async(mode)=>{
  const page=await browser.newPage();const errors=[];page.on('pageerror',e=>{errors.push(e.message);console.error(e.message)});
  await page.addInitScript(mode=>{
   window.calls=[];window.callbacks=new Map();window.listeners=new Map();window.pendingListen=[];
   let next=1;
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(event,id){const l=window.listeners.get(id);if(l)window.callbacks.delete(l.handler);window.listeners.delete(id)}};
   window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'fixture'},currentWebview:{label:'fixture'}},transformCallback(fn){const id=next++;window.callbacks.set(id,fn);return id},unregisterCallback(id){window.callbacks.delete(id)},invoke:async(command,args={})=>{
    window.calls.push({command,args});
    if(command==='plugin:event|listen'){const id=next++;window.listeners.set(id,args);if(mode==='late')await new Promise(resolve=>window.pendingListen.push(resolve));return id}
    if(command==='plugin:event|unlisten')return;
    if(command==='connect_ssh'){window.runId=args.runId;return args.runId}
    if(['disconnect_ssh','resize_pty','write_to_ssh'].includes(command))return;
    throw new Error('unexpected IPC '+command);
   }};
  },mode);
  await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__terminal_lifecycle');
  await page.waitForFunction(()=>typeof window.mountTerminal==='function');
  await page.evaluate(()=>window.mountTerminal());
  if(mode==='late'){
   await page.waitForFunction(()=>window.pendingListen.length===5);
   await page.evaluate(()=>window.closeTerminal());
   await page.evaluate(()=>window.pendingListen.forEach(resolve=>resolve()));
  }else{
   await page.waitForFunction(()=>window.calls.some(c=>c.command==='connect_ssh'));
   await page.evaluate(detach=>window.closeTerminal(detach),mode==='detach');
  }
  await page.waitForFunction(()=>window.listeners.size===0);
  await page.waitForTimeout(60);
  const state=await page.evaluate(()=>({calls:window.calls,callbacks:window.callbacks.size,runId:window.runId}));
  assert.deepEqual(errors,[]);
  assert.equal(state.callbacks,0,'all Tauri callback closures must release after close');
  const disconnected=state.calls.filter(c=>c.command==='disconnect_ssh');
  if(mode==='normal'){
   assert.equal(disconnected.length,1,'closing ordinary SSH tab must close backend session');
   assert.equal(disconnected[0].args.runId,state.runId,'cleanup must target only its own SSH run');
  }else{
   assert.equal(disconnected.length,0,mode+' must not disconnect adopted/unstarted session');
   if(mode==='late')assert.equal(state.calls.filter(c=>c.command==='connect_ssh').length,0,'closed terminal must not start late session');
  }
  await page.close();
 };
 await run('normal');await run('detach');await run('late');
 console.log('PASS real Terminal lifecycle: ordinary SSH close disconnects matching run; detach preserves session; late listeners release without starting session; Tauri callbacks release.');
}finally{await browser?.close();await server.close()}
