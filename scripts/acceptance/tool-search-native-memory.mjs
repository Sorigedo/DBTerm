// Actual SQL editor in native WKWebView; mocked IPC and disposable storage.
import {build,preview} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,writeFile,rm,readdir} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawn} from 'node:child_process';
import {execFileSync} from 'node:child_process';
const realIpc=process.env.DBTERM_MEMORY_TAURI==='1';
const dir=await mkdtemp(join(tmpdir(),realIpc?'dbterm-native-export-memory-':'dbterm-native-memory-'));
const entry="import React from'react';import{createRoot}from'react-dom/client';import ToolPage from'/src/components/Tools/ToolPage.tsx';import{useAppStore}from'/src/stores/appStore.ts';import'/src/index.css';\nuseAppStore.setState({tabs:[{id:'search',type:'tool',toolId:'base64',title:'\u641c\u7d22',connectionId:''}],activeTabId:'search'});const root=createRoot(document.getElementById('root'));root.render(React.createElement(ToolPage,{toolId:'base64'}));\nconst send=value=>webkit.messageHandlers.probe.postMessage(value);const tick=ms=>new Promise(r=>setTimeout(r,ms));const button=label=>document.querySelector('button[aria-label=\"'+label+'\"]');\n(async()=>{try{await tick(2000);send({stage:'baseline'});for(let cycle=0;cycle<3;cycle++){const input=document.querySelector('textarea');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,'token '.repeat(40000));input.dispatchEvent(new Event('input',{bubbles:true}));await tick(100);button('\u641c\u7d22\u5de5\u5177\u5185\u5bb9').click();await tick(100);const search=document.querySelector('.tool-search input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(search,'token');search.dispatchEvent(new Event('input',{bubbles:true}));await tick(1000);if(!document.querySelector('.tool-search-count').textContent.includes('/40000'))throw Error('incomplete matches');for(let i=0;i<30;i++){button('\u4e0b\u4e00\u4e2a\u5339\u914d').click();await tick(20)}await tick(500);send({stage:'loaded',cycle,dom:document.querySelectorAll('*').length});button('\u5173\u95ed\u641c\u7d22').click();await tick(300);}root.unmount();await tick(5000);send({stage:'settled',ok:true});}catch(error){send({stage:'failed',error:String(error),ok:false})}})();";
const plugin={name:'search-native-memory',enforce:'pre',resolveId(id){if(id==='/__memory.tsx')return '\0native-memory'},load(id){if(id==='\0native-memory')return entry},transform(code,id){if(process.env.DBTERM_SEARCH_BASELINE!=='1')return;if(id.endsWith('/textareaSearchHighlight.ts'))return code.replace('const registry = (CSS','const registry = undefined && (CSS');if(id.endsWith('/ToolSearch.tsx'))return code.replace('const changed = mirroredHits.current !== hits.current','const changed = true')}};
let server;
try{
 await build({root:process.cwd(),configFile:false,plugins:[react(),plugin],esbuild:{minifyWhitespace:true,minifyIdentifiers:false,minifySyntax:false},build:{outDir:dir,minify:'esbuild',rollupOptions:{input:'/__memory.tsx',output:{entryFileNames:'entry.js'}}},logLevel:'error'});
 const css=(await readdir(join(dir,'assets'))).filter(x=>x.endsWith('.css'));
 await writeFile(join(dir,'index.html'),'<html><head>'+css.map(x=>'<link rel="stylesheet" href="/assets/'+x+'">').join('')+'</head><body style="margin:0"><div id="root" style="height:850px"></div><script type="module" src="/entry.js"></script></body></html>');
 server=await preview({root:process.cwd(),configFile:false,build:{outDir:dir},preview:{host:'127.0.0.1',port:0}});
 const url='http://127.0.0.1:'+server.httpServer.address().port;
 let binary;let args;let env=process.env;
 if(realIpc){
  const database=join(dir,'fixture.sqlite');
  execFileSync('python3',['-c',"import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('CREATE TABLE fixture(value INTEGER)');c.execute('CREATE TABLE fixture_result(payload TEXT)');c.executemany('INSERT INTO fixture_result VALUES (?)',[(str(i)+':'+('payload_'+str(i))*256,) for i in range(2000)]);c.commit();c.close()",database]);
  await writeFile(join(dir,'fixture.json'),JSON.stringify({id:'native-export-disposable',name:'memory',type:'sqlite',filePath:database,useSsl:false,createdAt:0,updatedAt:0}));
  await writeFile(join(dir,'probe.js'),"window.addEventListener('error',e=>window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message:'page error '+e.message}));window.addEventListener('unhandledrejection',e=>window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message:'rejection '+String(e.reason)}));");
  binary=join(process.cwd(),'src-tauri/target/debug/examples/export_acceptance');args=[];env={...process.env,DBTERM_ACCEPTANCE_ROOT:dir,DBTERM_ACCEPTANCE_URL:url};
 }else{
  binary=join(dir,'native-memory');
  const compiled=await new Promise((resolve,reject)=>{const child=spawn('swiftc',['scripts/acceptance/editor-native-memory.swift','-o',binary],{stdio:'inherit'});child.on('error',reject);child.on('exit',resolve)});
  if(compiled!==0)throw Error('Swift compiler exit '+compiled);args=[url];
 }
 const exit=await new Promise((resolve,reject)=>{
  const child=spawn(binary,args,{env,stdio:realIpc?['ignore','pipe','pipe']:'inherit'});
  if(realIpc){let buffer='';child.stdout.on('data',data=>process.stdout.write(data));child.stderr.on('data',data=>{buffer+=data;const lines=buffer.split('\n');buffer=lines.pop();for(const line of lines){if(line.startsWith('probe: {')){const report=JSON.parse(line.slice(7));report.processSnapshot=execFileSync('/bin/ps',['-axo','pid,ppid,rss,comm'],{encoding:'utf8'}).split('\n').filter(row=>row.includes('WebKit')||row.includes('export_acceptance'));console.log(JSON.stringify(report));}else process.stderr.write(line+'\n');}});}
  const timeout=setTimeout(()=>{child.kill('SIGTERM');reject(Error('native probe timeout'));},420000);child.on('error',error=>{clearTimeout(timeout);reject(error)});child.on('exit',code=>{clearTimeout(timeout);resolve(code)});
 });
 if(exit!==0)throw Error('native probe exit '+exit);
}finally{if(server)await new Promise(r=>server.httpServer.close(r));await rm(dir,{recursive:true,force:true});}
