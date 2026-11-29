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
let entry=String.raw`import React from 'react';import{createRoot}from'react-dom/client';import{JsonTool}from'/src/components/Tools/tools/BasicTools.tsx';import'/src/index.css';
const send=value=>webkit.messageHandlers.probe.postMessage(value);const tick=ms=>new Promise(r=>setTimeout(r,ms));const root=createRoot(document.getElementById('root'));root.render(React.createElement('div',{className:'tool-page tool-page--json',style:{height:'850px'}},React.createElement(JsonTool)));
(async()=>{try{await tick(2000);send({stage:'baseline'});for(let cycle=0;cycle<3;cycle++){const input=document.querySelector('textarea');const json=JSON.stringify(Array.from({length:10000},(_,i)=>({id:i,label:'中文JSON审计-'+i,value:'payload'.repeat(6)})),null,2);const start=performance.now();Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,json);input.dispatchEvent(new Event('input',{bubbles:true}));await tick(100);Array.from(document.querySelectorAll('button')).find(b=>b.textContent.includes('校验 / 格式化')).click();await tick(2000);if(!document.querySelector('.json-tree__line-row'))throw Error('no tree');send({stage:'loaded',cycle,ms:performance.now()-start,chars:json.length,treeRows:document.querySelectorAll('.json-tree__line-row').length,dom:document.querySelectorAll('*').length});const result=document.querySelector('.json-result-view');result.scrollTop=result.scrollHeight;result.dispatchEvent(new Event('scroll'));await tick(200);if(!result.textContent.includes('中文JSON审计-9999'))throw Error('last row unavailable');Array.from(document.querySelectorAll('button')).find(b=>b.textContent.trim()==='清空').click();await tick(1000);send({stage:'cleared',cycle});}root.unmount();await tick(8000);send({stage:'settled',ok:true});}catch(e){send({stage:'failed',ok:false,error:String(e)})}})();`;
const plugin={name:'native-memory',enforce:'pre',resolveId(id){if(id==='/__memory.tsx')return '\0native-memory'},load(id){if(id==='\0native-memory')return entry},transform(code,id){if(process.env.DBTERM_JSON_BASELINE==='1'&&id.endsWith('/Tools/tools/BasicTools.tsx'))return code.replace('const virtualTree = resultRows.length > 500','const virtualTree = false').replace('const virtualGutter = sourceLines > 500','const virtualGutter = false');if(realIpc&&id.endsWith('/@tauri-apps/api/core.js'))return code.replace('return window.__TAURI_INTERNALS__.invoke(cmd, args, options);','return window.fixtureInvoke(cmd, args, options);')}};
if(process.env.DBTERM_MEMORY_DIAG_NO_HISTORY==='1')entry="import{useQueryHistoryStore}from'/src/stores/queryHistoryStore.ts';useQueryHistoryStore.setState({addQuery:()=>{}});"+entry;
entry=entry.replace('i<12','i<'+(process.env.DBTERM_MEMORY_CYCLES||12));
if(process.env.DBTERM_MEMORY_BATCH_ONLY==='1')entry=entry.replace('round<10','round<0');
if(process.env.DBTERM_MEMORY_IPC_DELAY)entry=entry.replace("executed++;return","await new Promise(r=>setTimeout(r,"+Number(process.env.DBTERM_MEMORY_IPC_DELAY)+"));executed++;return");
if(realIpc){
 entry=entry.replace(/window\.__TAURI_INTERNALS__=\{.*invoke:async\(command,args=\{\}\)=>\{/, 'window.fixtureInvoke=async(command,args={})=>{').replace('}};\nuseAppStore','};\nuseAppStore');
 entry=entry.replace('const send=value=>webkit.messageHandlers.probe.postMessage(value);',"const send=async value=>{await nativeInvoke('acceptance_progress',{message:JSON.stringify(value)});if(value.ok!==undefined){await new Promise(r=>setTimeout(r,100));await nativeInvoke('acceptance_result',{result:value});}};");
 entry=entry.replace("executed++;return{","executed++;return await nativeInvoke(command,{...args,id:'native-export-disposable'});return{");
 entry=entry.replace("editorRoot.unmount();","const countResult=await nativeInvoke('execute_query',{id:'native-export-disposable',sql:'SELECT COUNT(*) FROM fixture'});if(countResult.rows[0][0]!=='15000')throw Error('real SQLite count mismatch '+JSON.stringify(countResult));send({stage:'verified-native-rows',rows:countResult.rows[0][0]});editorRoot.unmount();");
}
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
