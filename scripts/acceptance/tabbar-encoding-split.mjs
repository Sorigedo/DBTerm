import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-today-ui-'));
const entry="import React from 'react';import{createRoot}from'react-dom/client';import TabBar from '/src/components/Workspace/TabBar.tsx';import GlobalTooltip from '/src/components/GlobalTooltip.tsx';import{useAppStore}from'/src/stores/appStore.ts';import'/src/index.css';document.documentElement.setAttribute('data-theme','light');useAppStore.setState({connections:[{id:'db',name:'\u6570\u636e\u5e93',type:'mysql'},{id:'ssh',name:'\u7ec8\u7aef',type:'ssh'}],tabs:[{id:'dbtab',connectionId:'db',title:'\u6570\u636e\u8868',type:'schema-browser'},{id:'sshtab',connectionId:'ssh',title:'\u7ec8\u7aef',type:'terminal'}],activeTabId:'dbtab',splitOn:false,paneBTabIds:[],activeBId:null});window.fixtureStore=useAppStore;createRoot(document.getElementById('root')).render(React.createElement(React.Fragment,null,React.createElement(TabBar),React.createElement(GlobalTooltip)));window.fixtureReady=true;";
const html='<html><body><div id=tools></div><h1>outside title</h1><div id=root style="width:1200px;height:900px"></div><script type=module src=/__today.tsx></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'today-ui',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__today'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__today',html));}else next();});},resolveId(id){if(id==='/__today.tsx')return '\0tabbar-encoding-fixture.tsx';},load(id){if(id==='\0tabbar-encoding-fixture.tsx')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});const page=await browser.newPage();const errors=[];page.on('console',m=>{if(m.type()==='error')console.error(m.text())});page.on('response',r=>{if(r.status()>=400)console.error(r.status(),r.url())});page.on('pageerror',e=>{errors.push(e.message);console.error(e.message)});
 await page.addInitScript(()=>{window.calls=[];window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};window.__TAURI_INTERNALS__={transformCallback:()=>1,invoke:async(command,args)=>{window.calls.push({command,args});if(command==='get_connection_password')return 'old-secret';if(command==='dr_probe_all')return[];if(command==='plugin:event|listen')return 1;if(command==='plugin:event|unlisten')return;throw Error(command);}};});
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__today');await page.waitForFunction(()=>window.fixtureReady);await page.getByRole('button',{name:'分屏工具',exact:true}).waitFor();
 assert.equal(await page.locator('.tab-split-btn').count(),0);
 const dbTools=page.getByRole('button',{name:'分屏工具',exact:true});
 await dbTools.click();await page.locator('.ctx-item__label').getByText('左右分屏',{exact:true}).click();assert.deepEqual(await page.evaluate(()=>({on:window.fixtureStore.getState().splitOn,dir:window.fixtureStore.getState().splitDir})),{on:true,dir:'h'});
 await dbTools.click();await page.locator('.ctx-item__label').getByText('取消左右分屏',{exact:true}).click();assert.equal(await page.evaluate(()=>window.fixtureStore.getState().splitOn),false);
 await dbTools.click();await page.locator('.ctx-item__label').getByText('上下分屏',{exact:true}).click();assert.equal(await page.evaluate(()=>window.fixtureStore.getState().splitDir),'v');
 await dbTools.click();await page.locator('.ctx-item__label').getByText('取消上下分屏',{exact:true}).click();assert.equal(await page.evaluate(()=>window.fixtureStore.getState().splitOn),false);
 await page.locator('[data-tip="新建查询"]').hover();await page.getByText('新建查询',{exact:true}).waitFor();
 const tips=await page.locator('[data-tip],[data-tooltip],[title]').evaluateAll(els=>els.flatMap(el=>['data-tip','data-tooltip','title'].map(k=>el.getAttribute(k)||'')));assert.ok(tips.includes('新建查询'));assert.ok(!tips.some(s=>/[\uE000-\uF8FF\uFFFD]/.test(s)));
 await page.evaluate(()=>window.fixtureStore.setState({activeTabId:'sshtab'}));assert.equal(await page.locator('.tab-split-btn').count(),0);const sshTools=page.getByRole('button',{name:'SSH 工具',exact:true});await sshTools.click();await page.getByRole('button',{name:'左右分屏',exact:true}).click();assert.equal(await page.evaluate(()=>window.fixtureStore.getState().splitOn),true);await sshTools.click();await page.getByRole('button',{name:'取消左右分屏',exact:true}).click();assert.equal(await page.evaluate(()=>window.fixtureStore.getState().splitOn),false);
 assert.deepEqual(errors,[]);console.log('PASS actual TabBar: database and SSH split controls collapsed, both database directions and cancellation, SSH split/cancel, Chinese new query tooltip; mock config only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
