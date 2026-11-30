import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const fixture=await mkdtemp(join(tmpdir(),'dbterm-update-prompt-'));
const entry=`import React from 'react';
import{createRoot}from'react-dom/client';
import AppUpdateDialog from '/src/components/AppUpdateDialog.tsx';
import ConfirmDialog from '/src/components/ConfirmDialog.tsx';
import{attachAppUpdateCheck,checkAppUpdate,useAppUpdateStore}from'/src/stores/appUpdateStore.ts';
import{useAppStore}from'/src/stores/appStore.ts';
import '/src/index.css';
window.checkUpdate=checkAppUpdate;window.updateStore=useAppUpdateStore;window.appStore=useAppStore;
window.stopUpdates=attachAppUpdateCheck();
createRoot(document.getElementById('root')).render(React.createElement(React.Fragment,null,React.createElement(AppUpdateDialog),React.createElement(ConfirmDialog)));window.ready=true;`;
const server=await createServer({root:process.cwd(),configFile:false,cacheDir:join(fixture,'cache'),plugins:[react(),{name:'update-prompt-fixture',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__prompt'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__prompt','<html><body><button id=outside>工作区</button><div id=root></div><script type=module src=/__prompt.tsx></script></body></html>'));}else next();});},resolveId(id){if(id==='/__prompt.tsx')return '\0prompt-fixture';},load(id){if(id==='\0prompt-fixture')return entry;}}],server:{host:'127.0.0.1',port:0}});
let browser;
try {
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1000,height:700}});const errors=[];page.on('pageerror',error=>errors.push(error.message));
 await page.addInitScript(()=>{
   window.latest='v0.2.3';window.failCheck=false;window.failDownload=false;window.failInstall=false;window.downloadAvailable=true;window.installs=[];window.checks=0;
   const callbacks=new Map();let sequence=0;
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:(_event,id)=>callbacks.delete(id)};
   window.__TAURI_INTERNALS__={transformCallback:callback=>{const id=++sequence;callbacks.set(id,callback);return id},invoke:async(command,args)=>{
     if(command==='plugin:app|version')return '0.2.2';
     if(command==='check_app_update'){window.checks++;if(window.failCheck)throw Error('offline');return{currentVersion:'0.2.2',latestVersion:window.latest,releaseUrl:'https://github.com/Sorigedo/DBTerm/releases/latest',downloadAvailable:window.downloadAvailable};}
     if(command==='plugin:event|listen'){window.progressCallback=callbacks.get(args.handler);return args.handler;}
     if(command==='plugin:event|unlisten')return;
     if(command==='download_app_update'){window.downloadedVersion=args.version;return new Promise((resolve,reject)=>{window.completeDownload=()=>window.failDownload?reject(Error('network interrupted')):resolve({version:args.version,assetName:'DBTerm_test.dmg',size:1048576});});}
     if(command==='install_app_update'){if(window.failInstall)throw Error('installer unavailable');window.installs.push(args.version);return;}
     if(command==='open_url'){window.openedUrl=args.url;return;}
     throw Error(command);
   }};
 });
 const url='http://127.0.0.1:'+server.httpServer.address().port+'/__prompt';
 await page.goto(url);await page.waitForFunction(()=>window.ready);
 const dialog=page.getByRole('dialog');await dialog.waitFor({timeout:4000});
 assert.ok((await dialog.innerText()).includes('0.2.3'));assert.ok((await dialog.innerText()).includes('0.2.2'));
 assert.equal(await page.getByRole('button',{name:'稍后提醒',exact:true}).evaluate(button=>button===document.activeElement),true);
 await page.getByRole('button',{name:'跳过此版本',exact:true}).click();assert.equal(await dialog.count(),0);
 assert.equal(await page.evaluate(()=>JSON.parse(localStorage.getItem('dbterm-update-preference')).skippedVersion),'v0.2.3');
 assert.ok(await page.evaluate(()=>!!window.updateStore.getState().release),'skip preserves update badge data');
 await page.reload();await page.waitForFunction(()=>window.ready&&window.updateStore.getState().checked);assert.equal(await dialog.count(),0,'skip survives restart');
 await page.evaluate(()=>{window.latest='v0.2.4';return window.checkUpdate()});await dialog.waitFor();
 await page.getByRole('button',{name:'稍后提醒',exact:true}).click();
 assert.equal(await page.evaluate(()=>JSON.parse(localStorage.getItem('dbterm-update-preference')).remindAfter),undefined);
 await page.evaluate(()=>window.checkUpdate());assert.equal(await dialog.count(),0,'later suppresses this application run');
 await page.reload();await page.waitForFunction(()=>window.ready);await page.evaluate(()=>{window.latest='v0.2.4';return window.checkUpdate()});await dialog.waitFor();
 await page.keyboard.press('Escape');assert.equal(await dialog.count(),0);await page.locator('#outside').focus();
 await page.evaluate(()=>window.checkUpdate(true));await dialog.waitFor();await page.keyboard.press('Escape');
 assert.equal(await page.locator('#outside').evaluate(button=>button===document.activeElement),true,'restores previous focus');
 await page.evaluate(()=>window.checkUpdate(true));await dialog.waitFor();
 await page.getByRole('button',{name:'后台下载更新',exact:true}).click();await page.waitForFunction(()=>!!window.completeDownload);
 await page.evaluate(()=>window.progressCallback({payload:{version:'v0.2.4',downloaded:524288,total:1048576}}));
 await page.getByText('50%',{exact:true}).waitFor();
 await page.getByRole('button',{name:'继续后台下载',exact:true}).click();assert.equal(await dialog.count(),0);
 await page.evaluate(()=>window.completeDownload());await page.getByRole('dialog',{name:'更新已准备就绪'}).waitFor();
 await page.getByRole('button',{name:'稍后安装',exact:true}).click();assert.equal(await dialog.count(),0);
 await page.evaluate(()=>window.checkUpdate(true));await dialog.waitFor();
 await page.evaluate(()=>window.appStore.setState({unsavedTabs:()=>[{title:'未保存查询'}]}));
 await page.getByRole('button',{name:'退出并安装',exact:true}).click();
 await page.getByText('有 1 项未保存的内容，退出将丢失这些更改。确定退出并安装更新吗？',{exact:true}).waitFor();
 await page.keyboard.press('Escape');assert.equal(await dialog.count(),1,'Escape cancels higher unsaved confirmation only');assert.deepEqual(await page.evaluate(()=>window.installs),[]);
 await page.getByRole('button',{name:'退出并安装',exact:true}).click();await page.getByRole('button',{name:'仍要退出并安装',exact:true}).click();
 await page.waitForFunction(()=>window.installs.length===1);assert.deepEqual(await page.evaluate(()=>window.installs),['v0.2.4']);
 await page.reload();await page.waitForFunction(()=>window.ready);await page.evaluate(()=>{window.latest='v0.2.4';return window.checkUpdate(true)});await dialog.waitFor();
 await page.evaluate(()=>{window.failDownload=true});await page.getByRole('button',{name:'后台下载更新',exact:true}).click();await page.waitForFunction(()=>!!window.completeDownload);await page.evaluate(()=>window.completeDownload());
 await page.getByRole('alert').waitFor();await page.evaluate(()=>{window.failDownload=false;window.completeDownload=null});
 await page.getByRole('button',{name:'重新下载',exact:true}).click();await page.waitForFunction(()=>!!window.completeDownload);await page.evaluate(()=>window.completeDownload());await page.getByRole('dialog',{name:'更新已准备就绪'}).waitFor();
 await page.evaluate(()=>{window.failInstall=true});await page.getByRole('button',{name:'退出并安装',exact:true}).click();await page.getByRole('alert').waitFor();
 assert.equal(await page.getByRole('button',{name:'退出并安装',exact:true}).isEnabled(),true,'installer error allows retry');
 await page.evaluate(()=>{window.failInstall=false;window.completeDownload=null});await page.getByRole('button',{name:'重新下载',exact:true}).click();await page.waitForFunction(()=>!!window.completeDownload);await page.evaluate(()=>window.completeDownload());await page.getByRole('dialog',{name:'更新已准备就绪'}).waitFor();
 await page.screenshot({path:'/tmp/dbterm-update-dialog-light.png'});await page.evaluate(async()=>{const{applyTheme}=await import('/src/stores/settingsStore.ts');applyTheme('jetbrainsGraphite',false)});await page.screenshot({path:'/tmp/dbterm-update-dialog-dark.png'});
 await page.setViewportSize({width:360,height:640});assert.ok(await dialog.evaluate(element=>element.getBoundingClientRect().right<=window.innerWidth&&element.getBoundingClientRect().left>=0));
 await page.reload();await page.waitForFunction(()=>window.ready);await page.evaluate(()=>{window.failCheck=true;return window.checkUpdate()});assert.equal(await dialog.count(),0,'offline automatic check remains silent after skip');
 await page.evaluate(()=>{window.failCheck=false;window.latest='v0.2.2';return window.checkUpdate(true)});assert.equal(await dialog.count(),0,'installed latest does not prompt');
 await page.evaluate(()=>{window.latest='v0.2.4';window.downloadAvailable=false;return window.checkUpdate(true)});await dialog.waitFor();await page.getByRole('button',{name:'前往发布页',exact:true}).click();assert.equal(await dialog.count(),0);
 assert.equal(await page.evaluate(()=>window.openedUrl),'https://github.com/Sorigedo/DBTerm/releases/latest');
 await page.evaluate(()=>window.stopUpdates());assert.deepEqual(errors,[]);
 console.log('PASS immediate startup prompt, persistent exact-version skip, next-launch reminder, manual override, focus/Escape, background progress/completion, download retry, unsaved installation confirmation, installation error retry, badge preservation, offline/latest silence and narrow layout; mocked native IPC.');
} finally {await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
