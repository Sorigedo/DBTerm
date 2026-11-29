import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-tool-search-'));
const entry="import React from'react';import{createRoot}from'react-dom/client';import ToolPage from'/src/components/Tools/ToolPage.tsx';import{useAppStore}from'/src/stores/appStore.ts';import'/src/index.css';let root;window.mountTool=id=>{root?.unmount();root=createRoot(document.getElementById('root'));useAppStore.setState({tabs:[{id:'tool',type:'tool',toolId:id,title:id,connectionId:''}],activeTabId:'tool',settingsOpen:false});root.render(React.createElement(ToolPage,{toolId:id}));};window.mountHidden=()=>{root?.unmount();root=createRoot(document.getElementById('root'));useAppStore.setState({tabs:[{id:'active',type:'tool',toolId:'base64',title:'active',connectionId:''},{id:'hidden',type:'tool',toolId:'json',title:'hidden',connectionId:''}],activeTabId:'active',settingsOpen:false});root.render(React.createElement(React.Fragment,null,React.createElement('div',{style:{display:'none'}},React.createElement(ToolPage,{toolId:'json'})),React.createElement(ToolPage,{toolId:'base64'})));};window.fixtureReady=true;";
const html='<html><body><h1>outside token title</h1><div id=root style="width:1100px;height:850px"></div><script type=module src=/__search.tsx></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'tool-search',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__search'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__search',html));}else next();});},resolveId(id){if(id==='/__search.tsx')return '\0search-fixture';},load(id){if(id==='\0search-fixture')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});const page=await browser.newPage({viewport:{width:1200,height:1000}});const errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__search');await page.waitForFunction(()=>window.fixtureReady);
 await page.evaluate(()=>window.mountTool('base64'));await page.locator('textarea').fill('token '.repeat(12000));
 await page.getByRole('button',{name:'搜索工具内容',exact:true}).click();const search=page.getByRole('textbox',{name:'搜索工具内容',exact:true});await search.fill('token');await page.waitForFunction(()=>document.querySelector('.tool-search-count')?.textContent==='1/12000');
 const session=await page.context().newCDPSession(page);await session.send('HeapProfiler.collectGarbage');const loaded=await session.send('Runtime.getHeapUsage');const nodes=await page.locator('.tool-search-textarea-overlay *').count();
 const original=await page.locator('.tool-search-textarea-overlay').evaluate(element=>{window.originalMirror=element;return element.textContent.length});
 for(let i=0;i<20;i++)await page.getByRole('button',{name:'下一个匹配',exact:true}).click();
 const reused=await page.locator('.tool-search-textarea-overlay').evaluate(element=>element===window.originalMirror);console.log(JSON.stringify({nodes,loadedHeap:loaded.usedSize,reused,chars:original}));
 if(process.env.DBTERM_SEARCH_BASELINE!=='1'){assert.ok(nodes<10,'match highlighting must not allocate one DOM element per hit');assert.ok(reused,'navigation reuses mirror');}
 assert.equal(await search.inputValue(),'token');assert.equal(await page.locator('textarea').inputValue(),'token '.repeat(12000));assert.equal(await page.locator('.tool-search-count').innerText(),'21/12000');
 await page.getByRole('button',{name:'关闭搜索',exact:true}).click();assert.equal(await page.locator('.tool-search-textarea-overlay').count(),0);await page.evaluate(()=>{Object.defineProperty(CSS,'highlights',{configurable:true,value:undefined});window.Highlight=undefined});await page.getByRole('button',{name:'搜索工具内容',exact:true}).click();await search.fill('token');await page.waitForFunction(()=>document.querySelectorAll('.tool-search-textarea-mirror mark').length===12000);await page.getByRole('button',{name:'下一个匹配',exact:true}).click();assert.equal(await page.locator('.tool-search-textarea-mirror mark.is-current').count(),1);await page.getByRole('button',{name:'关闭搜索',exact:true}).click();assert.equal(await page.locator('.tool-search-textarea-overlay').count(),0);await page.evaluate(()=>{window.originalMirror=null});await session.send('HeapProfiler.collectGarbage');console.log(JSON.stringify({closedHeap:(await session.send('Runtime.getHeapUsage')).usedSize}));assert.deepEqual(errors,[]);console.log('PASS complete 12000-match search, navigation reuse, bounded mirror DOM and disposal');

}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
