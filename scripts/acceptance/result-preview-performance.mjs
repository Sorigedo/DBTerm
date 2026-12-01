// Real result table; synthetic data and IPC only. Counts actual repeated serialization.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-preview-perf-'));
const entry="import React from'react';import{createRoot}from'react-dom/client';import Result from'/src/components/SqlEditor/ResultTable.tsx';import'/src/index.css';const root=createRoot(document.getElementById('root'));let result={columns:['audit_payload','nullable'],rows:Array.from({length:1000},(_,i)=>['row_'+i+'_'+('test文本'.repeat(1024)),null]),rowsAffected:0,executionTimeMs:1};window.renderResult=()=>root.render(React.createElement(Result,{result,connType:'mysql',running:false,error:'',active:true}));window.replaceResult=()=>{result={...result,rows:[['changed-result',null]]};window.renderResult()};window.emptyResult=()=>{result=null;window.renderResult()};window.renderResult();";
const html='<html><body><div id="root" style="height:700px"></div><script type="module" src="/__preview.tsx"></script></body></html>';
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'preview-perf',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__preview'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__preview',html))}else next()})},resolveId(id){if(id==='/__preview.tsx')return '\0preview'},load(id){if(id==='\0preview')return entry}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{window.formats=[];const original=JSON.stringify;JSON.stringify=function(value,...args){const measured=Array.isArray(value)&&value[0]&&Object.hasOwn(value[0],'audit_payload');const start=performance.now();const output=original.call(JSON,value,...args);if(measured)window.formats.push({ms:performance.now()-start,length:output.length});return output};window.__TAURI_INTERNALS__={invoke:async cmd=>{if(cmd==='plugin:clipboard-manager|write_text')return;throw Error('Unexpected IPC '+cmd)}}});
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__preview');await page.locator('.result-viewmenu__btn').click();await page.getByRole('button',{name:'JSON',exact:true}).click();await page.waitForFunction(()=>window.formats.length>0);
 const content=page.locator('.result-wrap pre');const first=await content.first().textContent();const parsed=JSON.parse(first);assert.equal(parsed.length,1000);assert.equal(parsed[999].nullable,null);assert.ok(parsed[999].audit_payload.startsWith('row_999_'));
 const before=await page.evaluate(()=>window.formats.length);for(let i=0;i<5;i++){await page.locator('.result-viewmenu__btn').click();await page.locator('.result-viewmenu__btn').click()}
 const after=await page.evaluate(()=>window.formats);console.log(JSON.stringify({before,after:after.length,formats:after}));assert.equal(await content.first().textContent(),first);
 if(process.env.DBTERM_PROBE_ONLY!=='1')assert.equal(after.length,before,'unrelated menu updates must reuse the existing formatted preview');
 await page.locator('.result-viewmenu__btn').click();await page.getByRole('button',{name:'文本',exact:true}).click();assert.ok((await content.first().textContent()).includes('row_999_'));
 await page.evaluate(()=>window.replaceResult());await page.getByText('changed-result',{exact:true}).waitFor();await page.locator('.result-viewmenu__btn').click();await page.getByRole('button',{name:'文本',exact:true}).click();await page.waitForFunction(()=>document.querySelector('.result-wrap pre')?.textContent.includes('changed-result'));assert.equal((await content.first().textContent()).includes('row_999_'),false);await page.locator('.result-viewmenu__btn').click();await page.getByRole('button',{name:'JSON',exact:true}).click();assert.equal(JSON.parse(await content.first().textContent())[0].audit_payload,'changed-result');await page.evaluate(()=>window.emptyResult());await page.getByText('执行查询',{exact:false}).waitFor();assert.deepEqual(errors,[]);console.log('PASS full JSON/text preview contents, unrelated updates, empty-result hook order; synthetic only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true})}
