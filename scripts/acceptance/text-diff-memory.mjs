import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import ts from 'typescript';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-diff-memory-'));
const root=fileURLToPath(new URL('../../',import.meta.url));
const entry="import {EditorView}from'@codemirror/view';import{getChunks}from'@codemirror/merge';window.inspectDiff=()=>{const a=EditorView.findFromDOM(document.querySelector('.cm-merge-a'));const b=EditorView.findFromDOM(document.querySelector('.cm-merge-b'));return {linesA:a.state.doc.lines,linesB:b.state.doc.lines,chunks:getChunks(a.state).chunks.map(c=>({fromA:c.fromA,toA:c.toA,fromB:c.fromB,toB:c.toB,precise:c.precise,left:a.state.doc.sliceString(c.fromA,Math.min(c.toA,a.state.doc.length)),right:b.state.doc.sliceString(c.fromB,Math.min(c.toB,b.state.doc.length))}))}};import React,{useState}from'react';import{createRoot}from'react-dom/client';import TextDiffTool from'/src/components/Tools/tools/TextDiffTool.tsx';import'/src/index.css';function Fixture(){const[open,setOpen]=useState(true);window.mountDiff=setOpen;return <div style={{padding:20,height:'100vh'}}>{open?<TextDiffTool/>:<span>已关闭</span>}</div>}createRoot(document.getElementById('root')).render(<Fixture/>);";
const html='<html><body><div id=root></div><script type=module src=/__diff-memory.tsx></script></body></html>';
const server=await createServer({root,configFile:false,cacheDir:join(fixture,'cache'),plugins:[{name:'diff-memory-fixture',enforce:'pre',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__diff-memory'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__diff-memory',html));}else next();});},resolveId(id){if(id==='/__diff-memory.tsx')return '\0diff-memory-fixture';},load(id){if(id==='\0diff-memory-fixture')return ts.transpileModule(entry,{compilerOptions:{jsx:ts.JsxEmit.ReactJSX,target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText;}},react()],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1200,height:900}});const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__diff-memory');await page.locator('.text-diff-tool').waitFor();
 const session=await page.context().newCDPSession(page);
 const memory=async()=>{await session.send('HeapProfiler.collectGarbage');return session.send('Runtime.getHeapUsage')};
 const baseline=await memory();const cycles=[];
 const original=Array.from({length:10000},(_,i)=>'第 '+String(i+1).padStart(5,'0')+' 行：中文数据库连接与终端测试内容 item='+i);
 const changed=[...original];changed[2499]+=' 已修改';changed.splice(5000,0,'中间新增第一行','中间新增第二行');changed[7501]+=' another change';
 for(let cycle=0;cycle<5;cycle++){
  if(cycle){await page.evaluate(()=>window.mountDiff(true));await page.locator('.text-diff-tool').waitFor();}
  const started=Date.now();
  await page.getByLabel('打开原始文件',{exact:true}).setInputFiles({name:'原始一万行.txt',mimeType:'text/plain',buffer:Buffer.from(original.join('\n'))});
  await page.getByLabel('打开修改后文件',{exact:true}).setInputFiles({name:'修改一万行.txt',mimeType:'text/plain',buffer:Buffer.from(changed.join('\n'))});
  await page.waitForFunction(()=>document.querySelector('.text-diff-status')?.textContent==='3 处差异',null,{timeout:30000}).catch(async error=>{console.log(await page.evaluate(()=>({status:document.querySelector('.text-diff-status')?.textContent,editors:document.querySelectorAll('.cm-editor').length,lines:document.querySelectorAll('.cm-line').length})));console.log(errors);throw error});
  assert.equal(await page.locator('.cm-mergeView').count(),1);assert.equal(await page.locator('.cm-editor').count(),2);
  const mapping=await page.evaluate(()=>window.inspectDiff());assert.equal(mapping.linesA,10000);assert.equal(mapping.linesB,10002);assert.equal(mapping.chunks.length,3);assert.ok(mapping.chunks.every(chunk=>chunk.precise),'large-document changes use precise engine mapping');assert.ok(mapping.chunks[0].right.includes('已修改'));assert.ok(mapping.chunks[1].right.includes('中间新增第一行')&&mapping.chunks[1].right.includes('中间新增第二行'));assert.ok(mapping.chunks[2].right.includes('another change'));
  const renderedLines=await page.locator('.cm-line').count();assert.ok(renderedLines<1000,'editor virtualizes 20002 document lines, rendered='+renderedLines);
  const elapsed=Date.now()-started;assert.ok(elapsed<30000,'large diff remains responsive');
  await page.getByRole('button',{name:'下一个',exact:true}).click();await page.getByRole('button',{name:'下一个',exact:true}).click();await page.getByRole('button',{name:'下一个',exact:true}).click();
  assert.equal(await page.locator('.text-diff-status').innerText(),'3 / 3 处差异');
  const loaded=await memory();
  await page.evaluate(()=>window.mountDiff(false));await page.locator('.text-diff-tool').waitFor({state:'detached'});
  assert.equal(await page.locator('.cm-mergeView,.cm-editor').count(),0,'close removes both editors');
  // Release one rendering frame before collecting disposal metrics.
  await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
  const closed=await memory();cycles.push({cycle:cycle+1,elapsedMs:elapsed,renderedLines,mapping,loadedHeap:loaded.usedSize,closedHeap:closed.usedSize});
 }
 assert.deepEqual(errors,[]);
 console.log(JSON.stringify({scenario:'Two approximately 10000-line Chinese text files, five create/load/navigate/destroy cycles',baselineHeap:baseline.usedSize,cycles},null,2));
 console.log('PASS large diff responsiveness, three aligned chunks, virtualized line DOM, five disposal cycles, zero duplicate MergeView/editors. Heap figures describe this isolated Chromium fixture only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
