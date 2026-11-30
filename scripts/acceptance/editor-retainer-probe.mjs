// Diagnostic only: production SQL editor with synthetic IPC and disposable browser storage.
import {build,preview} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,writeFile,readFile,readdir,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import assert from 'node:assert/strict';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const dir=await mkdtemp(join(tmpdir(),'dbterm-editor-retainer-'));
const source=await readFile('scripts/acceptance/editor-native-memory.mjs','utf8');
const backtick=String.fromCharCode(96);
const fixture=source.split('let entry=String.raw'+backtick)[1];
assert.ok(fixture,'native editor fixture entry must exist');
let entry=fixture.split('\n'+backtick+';')[0];
entry=entry.replace('const id=references[kind].length;',"const id=references[kind].length;if(kind==='view')value.dbtermEditorRetainerProbe=true;").replace('webkit.messageHandlers.probe.postMessage','window.fixtureReport');
entry='window.fixtureReports=[];window.fixtureReport=value=>window.fixtureReports.push(value);\n'+entry;
const plugin={name:'editor-retainer',enforce:'pre',resolveId(id){if(id==='/__retainer.tsx')return '\0editor-retainer'},load(id){if(id==='\0editor-retainer')return entry}};
let browser,server;
try{
 await build({root:process.cwd(),configFile:false,plugins:[react(),plugin],build:{outDir:dir,minify:true,rollupOptions:{input:'/__retainer.tsx',output:{entryFileNames:'entry.js'}}},logLevel:'error'});
 const css=(await readdir(join(dir,'assets'))).filter(x=>x.endsWith('.css'));
 await writeFile(join(dir,'index.html'),'<html><head>'+css.map(x=>'<link rel="stylesheet" href="/assets/'+x+'">').join('')+'</head><body><div id="root" style="height:850px"></div><script type="module" src="/entry.js"></script></body></html>');
 server=await preview({root:process.cwd(),configFile:false,build:{outDir:dir},preview:{host:'127.0.0.1',port:0}});
 browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();
 const errors=[];page.on('pageerror',error=>errors.push(String(error)));
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port);
 await page.waitForFunction(()=>Boolean(window.fixtureReports?.some(r=>r.ok!==undefined)),{},{timeout:180000});
 const reports=await page.evaluate(()=>window.fixtureReports);
 console.log(JSON.stringify({reports}));
 assert.deepEqual(errors,[],'fixture must not have page errors');
 assert.equal(reports.at(-1)?.ok,true,'fixture workload must finish');
 const cdp=await page.context().newCDPSession(page);
 const chunks=[];cdp.on('HeapProfiler.addHeapSnapshotChunk',({chunk})=>chunks.push(chunk));
 await cdp.send('HeapProfiler.takeHeapSnapshot',{reportProgress:false});
 const output=process.env.DBTERM_EDITOR_HEAP_SNAPSHOT||'/tmp/dbterm-editor-retainer.heapsnapshot';
 await writeFile(output,chunks.join(''));
 console.log(JSON.stringify({snapshot:output,bytes:chunks.reduce((sum,chunk)=>sum+chunk.length,0),note:'Snapshot may trigger collection; no explicit collectGarbage call.'}));
}finally{await browser?.close();if(server)await new Promise(resolve=>server.httpServer.close(resolve));await rm(dir,{recursive:true,force:true});}
