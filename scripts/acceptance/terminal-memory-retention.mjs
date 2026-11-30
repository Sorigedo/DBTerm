// Isolated actual Terminal lifecycle/heap probe, no Tauri or saved connections.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {writeFile} from 'node:fs/promises';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const entry="import React from 'react';import{createRoot}from'react-dom/client';import Terminal from '/src/components/Terminal/index.tsx';import'/src/index.css';let root;window.refs=[];window.mount=()=>{root=createRoot(document.getElementById('root'));root.render(React.createElement(Terminal,{sessionId:'memory-fixture',connectionId:'memory-fixture',connType:'ssh',active:true}));};window.close=()=>{root.unmount();root=null;window.fixtureTerminal=null};window.mount();";
const plugin={name:'terminal-memory-retention',enforce:'pre',transform(code,id){if(id.endsWith('/src/components/Terminal/index.tsx'))return code.replace('xtermRef.current = xterm','xtermRef.current = xterm; xterm.dbtermRetentionProbe=true; window.fixtureTerminal=xterm; window.refs.push({terminal:new WeakRef(xterm),element:new WeakRef(xterm.element),buffer:new WeakRef(xterm.buffer.active)})');},configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__terminal_memory'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__terminal_memory','<html><body><div id=root style="width:1000px;height:700px"></div><script type=module src=/__terminal_memory.tsx></script></body></html>'));}else next();});},resolveId(id){if(id==='/__terminal_memory.tsx')return '\0terminal-memory';},load(id){if(id==='\0terminal-memory')return entry;}};
const server=await createServer({root:process.cwd(),configFile:false,plugins:[react(),plugin],server:{host:'127.0.0.1',port:0}});let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__terminal_memory');await page.waitForFunction(()=>Boolean(window.fixtureTerminal));const cdp=await page.context().newCDPSession(page);const samples=[];
 const collect=async()=>{for(let i=0;i<4;i++){await cdp.send('HeapProfiler.collectGarbage');await page.waitForTimeout(50);}return {heap:await cdp.send('Runtime.getHeapUsage'),dom:await cdp.send('Memory.getDOMCounters'),retained:await page.evaluate(()=>window.refs.map(r=>({terminal:!!r.terminal.deref(),element:!!r.element.deref(),buffer:!!r.buffer.deref()})))};};
 samples.push({stage:'baseline',...await collect()});
 for(let cycle=0;cycle<10;cycle++){
  if(cycle){await page.evaluate(()=>window.mount());await page.waitForFunction(()=>Boolean(window.fixtureTerminal));}
  await page.evaluate(()=>new Promise(resolve=>{const t=window.fixtureTerminal;const line='memory-probe '+('abcdefghijklmnop'.repeat(64))+'\r\n';for(let i=0;i<1024;i++)t.write(line);t.write('',resolve)}));
  const pending=await page.evaluate(()=>({pending:window.fixtureTerminal._core._writeBuffer._pendingData,lines:window.fixtureTerminal.buffer.active.length}));assert.equal(pending.pending,0,'measure only after xterm parsed output');
  await page.evaluate(()=>window.close());const sample={stage:'closed',cycle,...await collect()};samples.push(sample);console.log(JSON.stringify(sample));
 }
 const chunks=[];cdp.on('HeapProfiler.addHeapSnapshotChunk',e=>chunks.push(e.chunk));await cdp.send('HeapProfiler.takeHeapSnapshot');await writeFile('/tmp/dbterm-terminal-retention.heapsnapshot',chunks.join(''));
 assert.deepEqual(errors,[]);const retained=samples.at(-1).retained;assert.equal(retained.filter(r=>r.terminal).length,0,'closed terminal instances must become unreachable');assert.equal(retained.filter(r=>r.element).length,0,'closed terminal DOM must become unreachable');console.log(JSON.stringify({ok:true,samples}));
}finally{await browser?.close();await server.close();}
