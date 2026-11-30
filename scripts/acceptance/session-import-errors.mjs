import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {zipSync,strToU8} from 'fflate';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-session-import-'));
const kinds=['Putty','SecureCrt','Xshell','Tabby','FinalShell','SshConfig'];
const entry=`import React from 'react';import{createRoot}from'react-dom/client';
${kinds.map(kind=>`import ${kind} from '/src/components/Settings/${kind}ImportDialog.tsx';`).join('\n')}
import{useAppStore}from'/src/stores/appStore.ts';import{useToastStore}from'/src/stores/toastStore.ts';import{useDbErrorStore}from'/src/stores/dbErrorStore.ts';import'/src/index.css';
window.appStore=useAppStore;window.toasts=useToastStore;window.errors=useDbErrorStore;let root;const dialogs={${kinds.join(',')}};
window.mount=(kind,partial=false)=>{root?.unmount();window.fixtureClosed=false;window.saves=[];window.persisted=[];window.fail=true;window.partial=partial;useToastStore.setState({toasts:[]});useDbErrorStore.getState().clear();useAppStore.setState({connections:[{id:'db',name:'existing database',type:'mysql',host:'same.test',port:22,username:'alice',createdAt:0,updatedAt:0}],loadConnections:async()=>{if(window.partial)useAppStore.setState({connections:[]})},saveConnection:async config=>{window.saves.push(config);if(window.fail&&(!window.partial||config.host==='second.test'))throw Error('fixture permission denied');window.persisted.push(config);useAppStore.setState(state=>({connections:[...state.connections,config]}));return config;}});root=createRoot(document.getElementById('root'));root.render(React.createElement(dialogs[kind],{onClose:()=>{window.fixtureClosed=true;root.unmount()}}));};window.ready=true;`;
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[...(process.env.DBTERM_IMPORT_RETRY_BASELINE?[{name:'pre-fix-retry-baseline',enforce:'pre',transform(source,id){if(kinds.some(kind=>id.endsWith('/Settings/'+kind+'ImportDialog.tsx')))return source.replace('[...savedEndpoints.current, ...connections','[...connections');}}]:[]),react(),{name:'session-import-fixture',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__import'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__import','<html><body><div id=root></div><script type=module src=/__import.tsx></script></body></html>'));}else next();});},resolveId(id){if(id==='/__import.tsx')return '\0session-import-fixture';},load(id){if(id==='\0session-import-fixture')return entry;}}],server:{host:'127.0.0.1',port:0}});
const inputs={
 Putty:{name:'fixture.reg',text:'Windows Registry Editor Version 5.00\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\fixture]\n"HostName"="same.test"\n"UserName"="alice"\n"PortNumber"=dword:00000016'},
 SecureCrt:{name:'fixture.ini',text:'S:"Protocol Name"=SSH2\nS:"Hostname"=same.test\nS:"Username"=alice\nD:"Port"=00000016'},
 Xshell:{name:'fixture.xsh',text:'[CONNECTION]\nProtocol=SSH\nHost=same.test\nPort=22\n[AUTHENTICATION]\nUserName=alice'},
 Tabby:{name:'config.yaml',text:'profiles:\n  ssh:\n    - name: fixture\n      type: ssh\n      options:\n        host: same.test\n        port: 22\n        user: alice'},
 FinalShell:{name:'root/conn/fixture_connect_config.json',text:JSON.stringify({host:'same.test',port:22,user_name:'alice',name:'fixture',conection_type:100})},
};
const fileInput=input=>({name:input.name,mimeType:'text/plain',buffer:Buffer.from(input.text)});
const partialInputs={
 Putty:[fileInput({name:'two.reg',text:inputs.Putty.text+'\n'+inputs.Putty.text.slice(inputs.Putty.text.indexOf('[')).replaceAll('fixture','second').replaceAll('same.test','second.test')})],
 SecureCrt:[fileInput(inputs.SecureCrt),fileInput({name:'second.ini',text:inputs.SecureCrt.text.replaceAll('same.test','second.test')})],
 Xshell:[{name:'two.xts',mimeType:'application/zip',buffer:Buffer.from(zipSync({'fixture.xsh':strToU8(inputs.Xshell.text),'second.xsh':strToU8(inputs.Xshell.text.replaceAll('same.test','second.test'))}))}],
 Tabby:[fileInput({name:'config.yaml',text:inputs.Tabby.text+'\n    - name: second\n      type: ssh\n      options:\n        host: second.test\n        port: 22\n        user: alice'})],
 FinalShell:[fileInput({name:inputs.FinalShell.name,text:JSON.stringify([JSON.parse(inputs.FinalShell.text),{host:'second.test',port:22,user_name:'alice',name:'second',conection_type:100}])})],
};
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage();const errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.addInitScript(()=>{window.__TAURI_INTERNALS__={invoke:async command=>{if(command==='parse_ssh_config')return[{alias:'fixture',hostname:'same.test',user:'alice',port:22,identityFile:'',proxyJump:''},...(window.partial?[{alias:'second',hostname:'second.test',user:'alice',port:22,identityFile:'',proxyJump:''}]:[])];throw Error(command);}};});
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__import');await page.waitForFunction(()=>window.ready);
 for(const kind of kinds){
  await page.evaluate(value=>window.mount(value),kind);
  if(kind!=='SshConfig'){const input=inputs[kind];await page.locator('input[type=file]').setInputFiles({name:input.name,mimeType:'text/plain',buffer:Buffer.from(input.text)});}
  const button=page.getByRole('button',{name:/^导入选中/});await button.waitFor();await page.waitForFunction(()=>Array.from(document.querySelectorAll('button')).some(button=>button.textContent.includes('导入选中')&&!button.disabled),{},{timeout:5000}).catch(async error=>{throw Error(kind+': '+await page.locator('body').innerText()+' | '+await page.evaluate(()=>window.errors.getState().error?.message)+' | '+error.message)});
  await button.click();await page.waitForFunction(()=>!!window.errors.getState().error);
  assert.equal(await page.evaluate(()=>window.saves.length),1,kind+' does not deduplicate against database');
  assert.match(await page.evaluate(()=>window.errors.getState().error.message),/1 条保存失败，可重试.*permission denied/,kind);
  assert.equal(await page.evaluate(()=>window.fixtureClosed),false,kind+' remains open on failure');
  assert.equal(await button.isEnabled(),true,kind+' allows retry');
  assert.equal(await page.evaluate(()=>window.toasts.getState().toasts.some(toast=>toast.type==='success')),false,kind+' does not report success on failure');
  await page.evaluate(()=>{window.fail=false});await button.click();await page.waitForFunction(()=>window.fixtureClosed);
  assert.equal(await page.evaluate(()=>window.saves.length),2,kind+' retries failed save');
  assert.equal(await page.evaluate(()=>window.appStore.getState().connections.filter(connection=>connection.type==='ssh').length),1,kind+' saves one SSH connection');
 }
 for(const kind of kinds){
  await page.evaluate(value=>window.mount(value,true),kind);
  if(kind!=='SshConfig')await page.locator('input[type=file]').setInputFiles(partialInputs[kind]);
  const button=page.getByRole('button',{name:/^导入选中/});
  await page.waitForFunction(()=>Array.from(document.querySelectorAll('button')).some(button=>button.textContent.includes('导入选中')&&!button.disabled));
  await button.click();await page.waitForFunction(()=>!!window.errors.getState().error);
  assert.equal(await page.evaluate(()=>window.saves.length),2,kind+' attempts both selected sessions');
  assert.equal(await page.evaluate(()=>window.persisted.length),1,kind+' retains the first successful save');
  assert.equal(await page.evaluate(()=>window.appStore.getState().connections.length),0,kind+' simulates swallowed list refresh failure');
  assert.equal(await page.evaluate(()=>window.fixtureClosed),false,kind+' partial failure remains retryable');
  await page.evaluate(()=>{window.fail=false});await button.click();await page.waitForFunction(()=>window.fixtureClosed);
  assert.deepEqual(await page.evaluate(()=>window.saves.map(config=>config.host)),['same.test','second.test','second.test'],kind+' retries only the failed endpoint after refresh clears store');
  assert.deepEqual(await page.evaluate(()=>window.persisted.map(config=>config.host)),['same.test','second.test'],kind+' never persists successful endpoint twice');
 }
 assert.deepEqual(errors,[]);console.log('PASS six real session import dialogs: database endpoint is not duplicate SSH; persistence failure is visible, no success toast or close, retry saves once; partial success plus failed refresh never recreates successful endpoints. Synthetic connections and mocked IPC only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
