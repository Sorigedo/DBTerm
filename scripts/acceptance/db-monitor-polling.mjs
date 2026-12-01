import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-db-monitor-'));
const names=['ProcessListPanel','TxMonitorPanel','GaleraPanel','ReplicationPanel','DashboardPanel'];
const entry="import React from 'react';import{createRoot}from'react-dom/client';"+names.map(n=>"import "+n+" from '/src/components/DbTools/"+n+".tsx';").join('')+"import'/src/index.css';const root=createRoot(document.getElementById('root'));const panels={"+names.join(',')+"};window.mountPanel=(name,type='mysql')=>root.render(React.createElement(panels[name],{connectionId:'fixture',connId:'fixture',connType:type,connName:'测试',embedded:true,onClose:()=>root.render(null)}));window.closePanel=()=>root.render(null);";
const html='<html><body><div id="root"></div><script type="module" src="/__monitor.tsx"></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'monitor-test',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__monitor'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__monitor',html))}else next()})},resolveId(id){if(id==='/__monitor.tsx')return '\0monitor'},load(id){if(id==='\0monitor')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;const reports=[];
try{
 await server.listen();browser=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 for(const name of names){
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
 window.confirm=()=>true;
 window.calls=[];window.pending=[];window.intervals=new Map();let id=90000;
 const interval=window.setInterval.bind(window),clear=window.clearInterval.bind(window);
 window.setInterval=(fn,ms,...args)=>{if(ms===3000||ms===5000){window.intervals.set(++id,()=>fn(...args));return id}return interval(fn,ms,...args)};
 window.clearInterval=id=>{window.intervals.delete(id);clear(id)};
 window.ticks=()=>{for(const fn of window.intervals.values())fn()};
 window.__TAURI_INTERNALS__={invoke:async(command,args)=>{window.calls.push({command,args});return new Promise((resolve,reject)=>window.pending.push({resolve,reject,command}))}};
 window.answer=(fail=false)=>{const p=window.pending.shift();if(fail){p.reject('临时网络失败');return}p.resolve(window.nextResponse!==undefined?((v)=>{delete window.nextResponse;return v})(window.nextResponse):p.command==='db_process_list'?[]:p.command==='execute_query'?{columns:[],rows:[]}:p.command==='db_instance_metrics'?{queries:1,connections:1,threadsRunning:0,uptimeS:1,bufPoolHit:1,dbType:'mysql'}:p.command==='mariadb_galera_status'?{isGalera:false}:{isReplica:false})};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__monitor');
 await page.waitForFunction(()=>typeof window.mountPanel==='function');await page.evaluate(n=>window.mountPanel(n),name);
 await page.waitForFunction(()=>window.calls.length===1);
 const checkbox=page.getByRole('checkbox');if(await checkbox.count()&&!await checkbox.first().isChecked())await checkbox.first().check();
 await page.waitForFunction(()=>window.intervals.size>0);
 await page.evaluate(()=>{for(let i=0;i<100;i++)window.ticks()});await page.waitForTimeout(40);
 const pendingCalls=await page.evaluate(()=>window.calls.length);reports.push({panel:name,pendingCalls});
 if(process.env.DBTERM_PROBE_ONLY!=='1'){
 assert.equal(pendingCalls,1,name+': 100 ticks must keep one outstanding refresh');
 const refresh=page.locator('[title=刷新], [data-tip=刷新]');if(await refresh.count()&&!await refresh.first().isDisabled())await refresh.first().click();assert.equal(await page.evaluate(()=>window.calls.length),1,'manual refresh reuses pending read');
 await page.evaluate(()=>window.answer(true));await page.waitForTimeout(30);await page.evaluate(()=>window.ticks());await page.waitForFunction(()=>window.calls.length===2);
 await page.evaluate(()=>window.answer());await page.waitForTimeout(30);await page.evaluate(()=>window.ticks());await page.waitForFunction(()=>window.calls.length===3);
 await page.evaluate(()=>window.closePanel());await page.waitForFunction(()=>window.intervals.size===0);
 await page.evaluate(()=>{window.answer();window.ticks()});await page.waitForTimeout(30);assert.equal(await page.evaluate(()=>window.calls.length),3);assert.deepEqual(errors,[]);
 if(name==='TxMonitorPanel'){
  await page.evaluate(n=>{window.calls=[];window.mountPanel(n)},name);await page.waitForFunction(()=>window.calls.length===1);
  await page.evaluate(()=>{window.nextResponse={columns:[],rows:[['17','test','fixture','2026-12-01',10,'active','select 1','0']]};window.answer()});await page.getByRole('button',{name:'KILL',exact:true}).waitFor();
  await page.evaluate(()=>window.ticks());await page.waitForFunction(()=>window.calls.length===2);
  await page.getByRole('button',{name:'KILL',exact:true}).click();await page.waitForFunction(()=>window.calls.length===3);
  await page.evaluate(()=>window.pending.splice(1,1)[0].resolve());await page.waitForTimeout(30);
  assert.equal(await page.evaluate(()=>window.calls.length),3,'mutation follow-up waits for the old read');
  await page.evaluate(()=>window.answer());await page.waitForFunction(()=>window.calls.length===4);
  assert.equal(await page.evaluate(()=>window.calls.at(-1).command),'execute_query','mutation must obtain a fresh read after the old request');
  await page.evaluate(()=>window.answer());await page.getByText('✓ 当前无进行中的事务',{exact:true}).waitFor();
  await page.evaluate(()=>window.closePanel());await page.waitForFunction(()=>window.intervals.size===0);
 }
 if(name==='DashboardPanel'||name==='ReplicationPanel'){
  await page.evaluate(n=>{window.calls=[];window.mountPanel(n,'mariadb')},name);await page.waitForFunction(()=>window.calls.length===1);
  const box=page.getByRole('checkbox');if(await box.count()&&!await box.first().isChecked())await box.first().check();
  await page.evaluate(()=>window.answer());const children=name==='DashboardPanel'?1:2;
  await page.waitForFunction(n=>window.pending.length===n,children);
  await page.evaluate(()=>{for(let i=0;i<100;i++)window.ticks()});await page.waitForTimeout(30);
  assert.equal(await page.evaluate(()=>window.calls.length),1+children,'MariaDB supplementary reads stay in the same pending refresh');
  await page.evaluate(()=>{while(window.pending.length)window.answer()});await page.waitForTimeout(30);await page.evaluate(()=>window.ticks());await page.waitForFunction(n=>window.calls.length===n,2+children);
  await page.evaluate(()=>window.answer());await page.waitForFunction(n=>window.pending.length===n,children);await page.evaluate(()=>{while(window.pending.length)window.answer()});await page.waitForTimeout(30);
  await page.evaluate(()=>window.closePanel());await page.waitForFunction(()=>window.intervals.size===0);
 }
 }
 await page.close();
 }
 console.log(JSON.stringify(reports));console.log(process.env.DBTERM_PROBE_ONLY==='1'?'PROBE completed':'PASS five DB monitors: no overlapping refresh, error recovery, later refresh, interval cleanup.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
