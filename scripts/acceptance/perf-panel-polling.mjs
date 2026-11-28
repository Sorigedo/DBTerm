// Actual SSH performance panel; deferred IPC, temporary browser and no SSH host.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-perf-panel-'));
const entry="import React from 'react';import {createRoot} from 'react-dom/client';import Panel from '/src/components/SshPanels/PerfPanel.tsx';import '/src/index.css';const root=createRoot(document.getElementById('root'));window.closePanel=()=>root.unmount();root.render(React.createElement(Panel,{sessionId:'fixture',onClose:window.closePanel}));";
const html='<html><body><div id=root></div><script type=module src=/__perf.tsx></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'perf-panel-probe',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__perf'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__perf',html));}else next();});},resolveId(id){if(id==='/__perf.tsx')return '\0perf-fixture';},load(id){if(id==='\0perf-fixture')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  window.calls=[];window.pending=[];window.ticks=[];
  const interval=window.setInterval.bind(window);window.setInterval=(fn,ms,...args)=>ms===5000?(window.ticks.push(()=>fn(...args)),123456):interval(fn,ms,...args);
  window.__TAURI_INTERNALS__={invoke:async(command,args)=>{if(command!=='get_server_perf')throw Error(command);window.calls.push(args);return new Promise(resolve=>window.pending.push(resolve));}};
  window.answer=(rx,tx)=>window.pending.shift()({hostname:'fixture',username:'root',uptime:'1h',os:'Linux',ip:'127.0.0.1',cpuTotal:10,cpuCores:[10],cpuCount:1,memTotal:1024,memUsed:512,swapTotal:0,swapUsed:0,diskTotal:1024,diskUsed:512,disks:[],netRx:rx,netTx:tx,processes:[{pid:1,name:'a',cpuPct:30,memMb:10,status:'S'},{pid:2,name:'b',cpuPct:10,memMb:30,status:'S'},{pid:3,name:'c',cpuPct:20,memMb:20,status:'S'}]});
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__perf');await page.waitForFunction(()=>window.calls.length===1);
 await page.evaluate(()=>{for(let i=0;i<100;i++)window.ticks[0]()});assert.equal(await page.evaluate(()=>window.calls.length),1,'pending perf request must not overlap');
 await page.evaluate(()=>window.answer(1000,2000));await page.getByText('fixture',{exact:true}).waitFor();
 await page.evaluate(()=>window.ticks[0]());await page.waitForFunction(()=>window.calls.length===2);await page.evaluate(()=>window.answer(2024,4048));
 await page.getByRole('button',{name:'网络',exact:false}).click();await page.waitForFunction(()=>document.querySelector('.perf-net-val.rx')?.textContent==='1.0 KB/s');
 assert.equal(await page.locator('.perf-net-val.tx').textContent(),'2.0 KB/s');
 await page.getByRole('button',{name:'进程',exact:false}).click();
 const order=()=>page.locator('.perf-proc-row .perf-proc-name').allTextContents();
 assert.deepEqual(await order(),['a','b','c']);await page.getByRole('button',{name:'%CPU',exact:true}).click();assert.deepEqual(await order(),['b','c','a']);await page.getByRole('button',{name:'%CPU ↑',exact:true}).click();assert.deepEqual(await order(),['a','c','b']);await page.getByRole('button',{name:'%CPU ↓',exact:true}).click();assert.deepEqual(await order(),['a','b','c']);
 await page.getByRole('button',{name:'内存',exact:true}).click();assert.deepEqual(await order(),['a','c','b']);await page.getByRole('button',{name:'内存 ↑',exact:true}).click();assert.deepEqual(await order(),['b','c','a']);await page.getByRole('button',{name:'内存 ↓',exact:true}).click();assert.deepEqual(await order(),['a','b','c']);
 await page.evaluate(()=>window.ticks[0]());await page.waitForFunction(()=>window.calls.length===3);await page.evaluate(()=>{window.closePanel();window.answer(4096,8192);for(let i=0;i<100;i++)window.ticks[0]()});await page.waitForTimeout(30);assert.equal(await page.evaluate(()=>window.calls.length),3);assert.deepEqual(errors,[]);
 console.log('PASS actual PerfPanel: 100 pending ticks keep one request, network deltas update, CPU/memory sort cycles restore source order, unmount ignores response and stops new requests; simulated IPC only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
