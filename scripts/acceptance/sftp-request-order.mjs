// Real SFTP UI components, deferred isolated IPC; no remote host or application data.
import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const entry="import React from 'react';import{createRoot}from'react-dom/client';import Panel from '/src/components/SshPanels/FileManagerPanel.tsx';import Window from '/src/components/SshPanels/FileManagerWindow.tsx';import'/src/index.css';const root=createRoot(document.getElementById('root'));window.show=(kind='panel',path='/start')=>root.render(kind==='panel'?React.createElement(Panel,{sessionId:'fixture',initialPath:path,onClose:()=>root.unmount()}):React.createElement(Window,{connId:'fixture',initialRemotePath:path}));window.show();";
const server=await createServer({root:process.cwd(),configFile:false,plugins:[react(),{name:'sftp-order',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__sftp'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__sftp','<html><body><div id=root></div><script type=module src=/__sftp.tsx></script></body></html>'));}else next();});},resolveId(id){if(id==='/__sftp.tsx')return '\0sftp-fixture';},load(id){if(id==='\0sftp-fixture')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{
  window.pending=[];window.writes=[];window.unexpected=[];window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
  window.__TAURI_INTERNALS__={transformCallback:()=>1,unregisterCallback:()=>{},metadata:{currentWindow:{label:'fixture'},currentWebview:{label:'fixture'}},invoke:async(command,args={})=>{
   if(command==='plugin:event|listen')return 1;if(command==='plugin:event|unlisten')return;
   if(command==='get_local_start_path')return '/local';
   if(command==='list_files'||command==='list_local_files')return new Promise((resolve,reject)=>window.pending.push({command,path:args.path,resolve,reject}));
   if(command==='read_remote_file')return 'original '+args.path;
   if(command==='write_remote_file')return new Promise((resolve,reject)=>window.writes.push({args,resolve,reject}));
   window.unexpected.push(command);throw Error(command);
  }};
  window.answer=(path,name=path,command='list_files')=>{const i=window.pending.findIndex(p=>p.path===path&&p.command===command);if(i<0)throw Error('missing '+command+' '+path);window.pending.splice(i,1)[0].resolve([{name,path:path+'/'+name,isDir:false,size:1,modified:'',permissions:''}]);};
 });
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__sftp');
 await page.waitForFunction(()=>window.pending.some(p=>p.path==='/start'));
 await page.evaluate(()=>window.show('panel','/new'));
 await page.waitForFunction(()=>window.pending.some(p=>p.path==='/new'));
 await page.evaluate(()=>window.answer('/new','new.txt'));await page.getByText('new.txt',{exact:true}).waitFor();
 await page.evaluate(()=>window.answer('/start','stale.txt'));await page.waitForTimeout(50);
 assert.equal(await page.getByText('stale.txt',{exact:true}).count(),0,'late old directory must not replace latest panel directory');
 console.log('PASS panel latest directory wins after stale success');
 await page.getByText('new.txt',{exact:true}).dblclick();await page.locator('textarea').waitFor();await page.locator('textarea').fill('updated');
 await page.locator('[data-tip="保存 (Ctrl+S)"]').click();await page.waitForFunction(()=>window.writes.length===1);
 await page.locator('[data-tip="关闭"]').click();await page.evaluate(()=>window.writes[0].resolve());await page.waitForTimeout(50);
 await page.getByText('new.txt',{exact:true}).dblclick();await page.locator('textarea').waitFor();
 assert.equal(await page.getByText(/Cannot read properties/).count(),0,'late save must not dereference closed textarea');
 await page.locator('textarea').fill('changed again');await page.locator('[data-tip="保存 (Ctrl+S)"]').click();await page.waitForFunction(()=>window.writes.length===2);
 await page.locator('[data-tip="关闭"]').click();await page.getByText('new.txt',{exact:true}).dblclick();await page.locator('textarea').waitFor();
 await page.evaluate(()=>window.writes[1].reject(Error('old save failure')));await page.waitForTimeout(50);
 assert.equal(await page.getByText('Error: old save failure',{exact:true}).count(),0,'previous editor generation must not poison reopened same-path editor');
 await page.locator('textarea').fill('current editor saved normally');await page.locator('[data-tip="保存 (Ctrl+S)"]').click();await page.waitForFunction(()=>window.writes.length===3);
 await page.evaluate(()=>window.writes[2].resolve());await page.waitForTimeout(50);
 assert.equal(await page.locator('textarea').inputValue(),'current editor saved normally','new generation remains editable and saves normally');
 console.log('PASS late save isolation; current editor still saves normally');
 await page.evaluate(()=>window.show('window','/remote-old'));await page.waitForFunction(()=>window.pending.some(p=>p.path==='/remote-old'));
 await page.evaluate(()=>window.show('window','/remote-new'));await page.waitForFunction(()=>window.pending.some(p=>p.path==='/remote-new'));
 await page.evaluate(()=>window.answer('/remote-new','remote-new.txt'));await page.getByText('remote-new.txt',{exact:true}).waitFor();
 await page.evaluate(()=>window.answer('/remote-old','remote-stale.txt'));await page.waitForTimeout(50);
 assert.equal(await page.getByText('remote-stale.txt',{exact:true}).count(),0,'late old window directory must not overwrite new response');
 console.log('PASS window remote latest directory wins');
 const local=page.locator('[data-fm-side="local"] .fm-pathbar input');await local.fill('/local-new');await local.press('Enter');await page.waitForFunction(()=>window.pending.some(p=>p.path==='/local-new'));
 await page.evaluate(()=>window.answer('/local-new','local-new.txt','list_local_files'));await page.getByText('local-new.txt',{exact:true}).waitFor();
 await page.evaluate(()=>{for(const p of [...window.pending].filter(p=>p.command==='list_local_files'))window.answer(p.path,'local-stale.txt','list_local_files');});await page.waitForTimeout(50);
 assert.equal(await page.getByText('local-stale.txt',{exact:true}).count(),0,'late local directory must not overwrite current directory');
 console.log('PASS window local latest directory wins');
 assert.deepEqual(errors,[]);assert.deepEqual(await page.evaluate(()=>window.unexpected),[]);
 console.log('PASS SFTP panel/window latest directory ordering, local ordering, save-then-close safety, reopened same-file isolation; simulated IPC only.');
}finally{await browser?.close();await server.close();}
