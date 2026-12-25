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
let entry=String.raw`
import React from 'react';import{createRoot}from'react-dom/client';import{EditorView}from'@codemirror/view';import{historyField}from'@codemirror/commands';import Editor from '/src/components/SqlEditor/index.tsx';import{useAppStore}from'/src/stores/appStore.ts';import{useQueryHistoryStore}from'/src/stores/queryHistoryStore.ts';import'/src/index.css';
const references={result:[],rows:[],view:[],editorState:[],document:[],undoHistory:[],queryHistory:[],sentinel:[]};
const finalized=Object.fromEntries(Object.keys(references).map(kind=>[kind,new Set()]));
const registry=typeof FinalizationRegistry==='function'?new FinalizationRegistry(({kind,id})=>finalized[kind].add(id)):null;
const track=(kind,value)=>{if(!value||typeof value!=='object')return;const id=references[kind].length;references[kind].push(new WeakRef(value));registry?.register(value,{kind,id});};
const trackEditor=view=>{track('editorState',view.state);track('document',view.state.doc);track('undoHistory',view.state.field(historyField,false));};
const memoryStats=(observeWeak=true)=>({domNodes:document.getElementsByTagName('*').length,editorDomNodes:document.querySelectorAll('.cm-editor').length,resultDomNodes:document.querySelectorAll('.result-table').length,created:Object.fromEntries(Object.entries(references).map(([kind,refs])=>[kind,refs.length])),live:observeWeak?Object.fromEntries(Object.entries(references).map(([kind,refs])=>[kind,refs.filter(ref=>ref.deref()).length])):null,finalized:Object.fromEntries(Object.entries(finalized).map(([kind,ids])=>[kind,ids.size])),queryHistoryEntries:useQueryHistoryStore.getState().entries.length,queryHistorySqlChars:useQueryHistoryStore.getState().entries.reduce((sum,entry)=>sum+entry.sql.length,0),weakObservation:observeWeak,finalizationSupported:Boolean(registry)});
const nativeInvoke=window.__TAURI_INTERNALS__?.invoke;const send=value=>webkit.messageHandlers.probe.postMessage({...value,retention:memoryStats(value.stage!=='quiet')});let executed=0;let batch=false;const queryOnly=__QUERY_ONLY__;const useNativeIpc=__REAL_IPC__;
window.__TAURI_INTERNALS__={...window.__TAURI_INTERNALS__,ipc:window.__TAURI_INTERNALS__?.ipc,transformCallback:window.__TAURI_INTERNALS__?.transformCallback??(()=>1),unregisterCallback:window.__TAURI_INTERNALS__?.unregisterCallback??(()=>{}),runCallback:window.__TAURI_INTERNALS__?.runCallback,metadata:{currentWindow:{label:'memory'},currentWebview:{label:'memory'}},invoke:async(command,args={})=>{
 if(command==='ack_query_rows')return useNativeIpc?nativeInvoke(command,args):undefined;if(command==='db_tx_status')return false;if(['list_tables','list_routines','table_columns'].includes(command))return[];if(command==='schema_columns')return{};if(command==='plugin:event|listen')return 1;if(command==='plugin:event|unlisten')return;
 __QUERY_HANDLER__
 throw Error('unexpected IPC '+command);
}};
useAppStore.setState({connections:[{id:'fixture',name:'fixture',type:'sqlite',filePath:':memory:',useSsl:false,createdAt:0,updatedAt:0}],tabs:[{id:'query-fixture',connectionId:'fixture',type:'query',title:'test',meta:{schema:'main'}}],activeTabId:'query-fixture',activeAId:'query-fixture'});
const trackResult=result=>{if(!batch){track('result',result);track('rows',result.rows);track('sentinel',{});}return result;};
let editorRoot=createRoot(document.getElementById('root'));editorRoot.render(React.createElement(Editor,{tabId:'query-fixture',connectionId:'fixture',connType:'sqlite'}));
const tick=ms=>new Promise(r=>setTimeout(r,ms));const wait=async(fn,label)=>{const until=Date.now()+180000;while(!fn()){if(Date.now()>until)throw Error('timeout '+label);await tick(20)}};
const close=()=>document.querySelector('[data-tip="关闭结果区并释放结果（再次执行自动打开）"]');
const run=sql=>useAppStore.setState({pendingRun:{'query-fixture':sql}});
(async()=>{try{await wait(()=>document.querySelector('.cm-editor'),'mount');await tick(1000);send({stage:'baseline'});
if(queryOnly){if(!useNativeIpc)throw Error('query-only acceptance requires real Tauri IPC');const before=executed;run('SELECT payload FROM fixture_result LIMIT 15000');await wait(()=>executed>before&&close()&&!close().disabled,'15,000-row result');await wait(()=>document.querySelector('.result-statusbar__info')?.textContent.includes('共 15000 行'),'all streamed rows');const direct=await nativeInvoke('execute_query',{id:'native-export-disposable',sql:'SELECT payload FROM fixture_result LIMIT 1'});const count=await nativeInvoke('execute_query',{id:'native-export-disposable',sql:'SELECT COUNT(*) FROM fixture_result'});if(direct.rows?.length!==1||!direct.rows[0][0]?.startsWith('0:payload_0')||count.rows?.[0]?.[0]!=='15000')throw Error('streamed/direct SQLite result mismatch '+JSON.stringify({directRows:direct.rows?.length,directFirstCell:direct.rows?.[0]?.[0],directCount:count.rows?.[0]?.[0]}));send({stage:'query-complete',rows:15000,uiStatus:document.querySelector('.result-statusbar__info')?.textContent,directRows:direct.rows?.length,directFirstCell:direct.rows?.[0]?.[0],directCount:count.rows?.[0]?.[0]});close().click();await tick(500);}
else{
for(let i=0;i<12;i++){const before=executed;run('SELECT payload FROM fixture_result');await wait(()=>executed>before&&close()&&!close().disabled,'result');await wait(()=>document.querySelector('.result-table')?.textContent.includes('payload_'),'result paint');track('queryHistory',useQueryHistoryStore.getState().entries);send({stage:'loaded',cycle:i});close().click();await tick(300);send({stage:'closed',cycle:i});}
for(const count of [5000,10000]){batch=true;const start=performance.now();const before=executed;run(Array.from({length:count},(_,i)=>'INSERT INTO fixture VALUES ('+i+');').join('\n'));await wait(()=>executed===before+count&&close()&&!close().disabled,'batch '+count);await wait(()=>document.querySelector('.sql-summary__table tbody tr'),'summary paint');const rendered=document.querySelectorAll('.sql-summary__table tbody tr').length;if(rendered>100)throw Error('summary not virtualized');send({stage:'batch',count,executed:executed-before,ms:performance.now()-start,renderedSummaryRows:rendered});close().click();await tick(500);}
await(async function editFixture(){let view=EditorView.findFromDOM(document.querySelector('.cm-editor'));if(!view)throw Error('editor missing');
track('view',view);trackEditor(view);track('queryHistory',useQueryHistoryStore.getState().entries);
view.dispatch({changes:{from:0,to:view.state.doc.length,insert:Array.from({length:5000},(_,i)=>'SELECT '+i+';').join('\n')}});
for(let round=0;round<10;round++){for(let i=0;i<100;i++){view.dispatch({changes:{from:view.state.doc.length,insert:' -- edit '+i}})}trackEditor(view);await tick(100);send({stage:'editing',edits:(round+1)*100,documentChars:view.state.doc.length});}
view=null;})();
}
await tick(0);editorRoot.unmount();editorRoot=null;await tick(5000);send({stage:'unmounted',executed});for(let elapsedMs=10000;elapsedMs<=30000;elapsedMs+=5000){await tick(5000);send({stage:'quiet',elapsedMs});}await send({stage:'settled',ok:true,elapsedMs:30000});}catch(error){send({stage:'failed',ok:false,error:String(error)})}})();
`;
entry=entry.replace('__QUERY_HANDLER__',realIpc
 ? "if(command==='execute_query_stream'){executed++;return trackResult(await nativeInvoke(command,{...args,id:'native-export-disposable'}));}"
 : "if(command==='execute_query_stream'){executed++;const result=trackResult({columns:batch?[]:['payload'],rows:batch?[]:Array.from({length:2000},(_,i)=>[i+':'+('payload_'+i).repeat(256)]),rowsAffected:batch?1:0,executionTimeMs:1,isSelect:!batch,truncated:false});args.rowsChannel.onmessage({rows:result.rows,done:true});return {...result,rows:[]};}");
entry=entry.replace('__QUERY_ONLY__',process.env.DBTERM_MEMORY_QUERY_ONLY==='1'?'true':'false');
entry=entry.replace('__REAL_IPC__',realIpc?'true':'false');
const plugin={name:'native-memory',enforce:'pre',resolveId(id){if(id==='/__memory.tsx')return '\0native-memory'},load(id){if(id==='\0native-memory')return entry},transform(code,id){if(realIpc&&id.endsWith('/@tauri-apps/api/core.js'))return code.replace('return window.__TAURI_INTERNALS__.invoke(cmd, args, options);','return window.fixtureInvoke(cmd, args, options);')}};
if(process.env.DBTERM_MEMORY_DIAG_NO_HISTORY==='1')entry="import{useQueryHistoryStore}from'/src/stores/queryHistoryStore.ts';useQueryHistoryStore.setState({addQuery:()=>{}});"+entry;
entry=entry.replace('i<12','i<'+(process.env.DBTERM_MEMORY_CYCLES||12));
if(process.env.DBTERM_MEMORY_BATCH_ONLY==='1')entry=entry.replace('round<10','round<0');
if(process.env.DBTERM_MEMORY_IPC_DELAY)entry=entry.replace("executed++;return","await new Promise(r=>setTimeout(r,"+Number(process.env.DBTERM_MEMORY_IPC_DELAY)+"));executed++;return");
if(realIpc){
 entry=entry.replace(/window\.__TAURI_INTERNALS__=\{.*invoke:async\(command,args=\{\}\)=>\{/, 'window.fixtureInvoke=async(command,args={})=>{').replace('}};\nuseAppStore','};\nuseAppStore');
 entry=entry.replace("const send=value=>webkit.messageHandlers.probe.postMessage({...value,retention:memoryStats(value.stage!=='quiet')});","const send=async value=>{value={...value,retention:memoryStats(value.stage!=='quiet')};await nativeInvoke('acceptance_progress',{message:JSON.stringify(value)});if(value.ok!==undefined){await new Promise(r=>setTimeout(r,100));await nativeInvoke('acceptance_result',{result:value});}};");
 entry=entry.replace("editorRoot.unmount();","if(!queryOnly){const countResult=await nativeInvoke('execute_query',{id:'native-export-disposable',sql:'SELECT COUNT(*) FROM fixture'});if(countResult.rows[0][0]!=='15000')throw Error('real SQLite count mismatch '+JSON.stringify(countResult));send({stage:'verified-native-rows',rows:countResult.rows[0][0]});}editorRoot.unmount();");
}
let server;
try{
 await build({root:process.cwd(),configFile:false,plugins:[react(),plugin],build:{outDir:dir,minify:true,rollupOptions:{input:'/__memory.tsx',output:{entryFileNames:'entry.js'}}},logLevel:'error'});
 const css=(await readdir(join(dir,'assets'))).filter(x=>x.endsWith('.css'));
 await writeFile(join(dir,'index.html'),'<html><head>'+css.map(x=>'<link rel="stylesheet" href="/assets/'+x+'">').join('')+'</head><body style="margin:0"><div id="root" style="height:850px"></div><script type="module" src="/entry.js"></script></body></html>');
 server=await preview({root:process.cwd(),configFile:false,build:{outDir:dir},preview:{host:'127.0.0.1',port:0}});
 const url='http://127.0.0.1:'+server.httpServer.address().port;
 let binary;let args;let env=process.env;
 if(realIpc){
  const database=join(dir,'fixture.sqlite');
  const resultRows=Number(process.env.DBTERM_MEMORY_RESULT_ROWS||(process.env.DBTERM_MEMORY_QUERY_ONLY==='1'?15000:2000));
  execFileSync('python3',['-c',"import sqlite3,sys;c=sqlite3.connect(sys.argv[1]);c.execute('CREATE TABLE fixture(value INTEGER)');c.execute('CREATE TABLE fixture_result(payload TEXT)');c.executemany('INSERT INTO fixture_result VALUES (?)',[(str(i)+':'+('payload_'+str(i))*256,) for i in range(int(sys.argv[2]))]);c.commit();assert c.execute('SELECT COUNT(*) FROM fixture_result').fetchone()[0]==int(sys.argv[2]);c.close()",database,String(resultRows)]);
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
