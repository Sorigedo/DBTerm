// Real Workspace and SSH file manager, isolated IPC and no real hosts.
import assert from 'node:assert/strict'
import { createServer } from 'vite'
import react from '@vitejs/plugin-react'
const { chromium, webkit } = await import(process.env.DBTERM_PLAYWRIGHT_MODULE || 'playwright')
const entry = `
import React from 'react'
import {createRoot} from 'react-dom/client'
import FileManagerWindow from '/src/components/SshPanels/FileManagerWindow.tsx'
import Workspace from '/src/components/Workspace/index.tsx'
import {useAppStore} from '/src/stores/appStore.ts'
import '/src/index.css'
const tab = {id:'term-1',connectionId:'host',type:'terminal',title:'fixture'}
window.app=useAppStore
useAppStore.setState({connections:[{id:'host',type:'ssh',name:'fixture'}],tabs:[tab],activeTabId:tab.id,activeAId:tab.id,activeSshPanel:'files',termCwd:{'term-1':'/www'}})
const params = new URLSearchParams(location.search)
createRoot(document.getElementById('root')).render(params.has('fileManager')
  ? React.createElement(FileManagerWindow,{connId:params.get('connId'), initialRemotePath:params.get('remotePath')})
  : React.createElement(Workspace))
`
const server = await createServer({
  configFile: false, plugins: [react(), {
    name: 'sftp-dual-fixture', enforce: 'pre',
    resolveId(id) { if (id === '/__dual.tsx') return '\0dual.tsx' },
    load(id) {
      if (id === '\0dual.tsx') return entry
      if (id.endsWith('/Terminal/index.tsx')) return 'export default function Terminal(){return null}'
    },
    configureServer(s) {
      s.middlewares.use(async (req, res, next) => {
        if (req.url.split('?')[0] !== '/__dual') return next()
        res.setHeader('Content-Type','text/html')
        res.end(await s.transformIndexHtml('/__dual','<html><body><div id="root" style="display:flex;height:100vh"></div><script type="module" src="/__dual.tsx"></script></body></html>'))
      })
    },
  }], server: {host:'127.0.0.1',port:0},
})
let browser
try {
  await server.listen()
  browser = process.env.DBTERM_BROWSER === 'webkit'
    ? await webkit.launch({executablePath:process.env.DBTERM_TEST_WEBKIT})
    : await chromium.launch({executablePath: process.env.DBTERM_TEST_CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
  const context = await browser.newContext({viewport:{width:1360,height:840}})
  const page = await context.newPage()
  page.setDefaultTimeout(5000)
  const errors = []
  page.on('pageerror', e => errors.push(e.message))
  await page.context().addInitScript(() => {
    window.calls = []
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {unregisterListener(){}}
    window.__TAURI_INTERNALS__ = {
      metadata:{currentWindow:{label:'fixture'},currentWebview:{label:'fixture'}},
      transformCallback:()=>1, unregisterCallback(){},
      async invoke(cmd,args={}) {
        window.calls.push({cmd,args})
        if (cmd.startsWith('plugin:')) return 1
        if (cmd === 'compare_ssh_directories') return {
          equal: 2, excluded: 1, changes: [
            {path:'src/index.php',kind:'modified',local:'new',remote:'old'},
            {path:'new.php',kind:'new',local:'new',remote:null},
            {path:'server.php',kind:'remote',local:null,remote:null},
            {path:'link',kind:'conflict',local:null,remote:null},
          ],
        }
        if (cmd === 'upload_ssh_change') return
        if (cmd === 'get_local_start_path') return '/project'
        if (cmd === 'list_files' || cmd === 'list_local_files') {
          const names = args.path === '/long' ? Array.from({length:60},(_,i)=> 'item-'+i) : args.path === '/www/assets' && window.conflict ? ['index.php'] : args.path === '/project' ? ['src','local.php','config.php'] : args.path === '/www' ? ['assets','index.php','app.php'] : []
          return names.map((name,i)=>({name,path:args.path+'/'+name,isDir:i===0,size:10,permissions:'',modified:'2026-12-25 12:30'}))
        }
        if (cmd === 'read_remote_file' || cmd === 'preview_local_text') return 'preview '+args.path
        if (['upload_file_path','upload_dir','download_file_to','download_dir_to','create_ssh_archive','rename_file'].includes(cmd)) return '/project/result'
        throw Error(cmd)
      },
    }
  })
  await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__dual')
  const pane = side => page.locator('[data-fm-side="'+side+'"]')
  const local = pane('local'), remote = pane('remote')
  const calls = cmd => page.evaluate(cmd=>window.calls.filter(c=>c.cmd===cmd).map(c=>c.args),cmd)
  const row = (panel,name) => panel.locator('.file-row').filter({hasText:name})
  const drag = async (source,dest) => {
    const a=await source.boundingBox(), b=await dest.boundingBox()
    await page.mouse.move(a.x+22,a.y+a.height/2)
    await page.mouse.down()
    await page.mouse.move(b.x+22,b.y+b.height/2,{steps:8})
    await page.mouse.up()
  }
  await row(remote,'index.php').waitFor()
  const sizeWidth = panel => panel.locator('.file-list-header__size').evaluate(el=>el.offsetWidth)
  const before = await sizeWidth(remote)
  const handle = remote.getByLabel('调整大小列宽')
  const box = await handle.boundingBox()
  await page.mouse.move(box.x + 6,box.y + 10)
  await page.mouse.down()
  await page.mouse.move(box.x - 24,box.y + 10,{steps:5})
  await page.mouse.up()
  assert.equal(await sizeWidth(remote),before+30)
  assert.equal(await sizeWidth(local),before)
  assert.equal(await remote.locator('.file-row__size').first().evaluate(el=>el.offsetWidth),before+30)
  await handle.dblclick()
  assert.equal(await sizeWidth(remote),before)
  assert.equal((await calls('list_files'))[0].id,'host')
  assert.equal(await page.locator('.workspace-body').evaluate(el=>getComputedStyle(el).flexDirection),'column')
  for (const [panel,name,path] of [[remote,'index.php','/www'],[local,'local.php','/project']]) {
    await row(panel,name).dblclick()
    assert.equal(await page.locator('dialog textarea').inputValue(),'preview '+path+'/'+name)
    await page.keyboard.press('Escape')
  }
  await row(remote,'index.php').click()
  await page.keyboard.press('Meta+a')
  assert.equal(await remote.locator('.file-row--selected').count(),3)
  await page.getByLabel('移到右侧').click()
  assert.equal(await remote.locator('.file-row--selected').count(),3)
  assert.equal(await page.locator('.workspace-body').evaluate(el=>getComputedStyle(el).flexDirection),'row')
  await page.getByLabel('移到底部').click()
  await remote.getByText('压缩下载',{exact:true}).click()
  assert.deepEqual((await calls('create_ssh_archive'))[0].names,['assets','index.php','app.php'])
  await drag(row(remote,'index.php'),local)
  await page.waitForFunction(()=>window.calls.filter(c=>c.cmd==='download_file_to').length===2)
  assert.equal((await calls('download_dir_to')).length,1)
  await row(local,'local.php').click()
  await row(local,'config.php').click({modifiers:['Shift']})
  await drag(row(local,'local.php'),remote)
  await page.waitForFunction(()=>window.calls.filter(c=>c.cmd==='upload_file_path').length===2)
  assert.deepEqual((await calls('upload_file_path')).map(c=>c.remotePath),['/www/local.php','/www/config.php'])
  await drag(row(remote,'index.php'),row(remote,'assets'))
  await page.getByRole('button',{name:'移动',exact:true}).click()
  assert.deepEqual(await calls('rename_file'),[{id:'host',from:'/www/index.php',to:'/www/assets/index.php'}])
  await row(remote,'index.php').click()
  await row(remote,'app.php').click({modifiers:['Meta']})
  assert.equal(await remote.locator('.file-row--selected').count(),2)
  await page.evaluate(()=>{ window.conflict=true })
  await drag(row(remote,'app.php'),row(remote,'assets'))
  await page.getByRole('button',{name:'移动',exact:true}).click()
  await page.getByText(/目标已有同名项/).waitFor()
  assert.equal((await calls('rename_file')).length,1)
  await page.evaluate(()=>{ window.conflict=false })
  await drag(row(remote,'index.php'),row(remote,'assets'))
  await page.getByRole('button',{name:'移动',exact:true}).click()
  await page.waitForFunction(()=>window.calls.filter(c=>c.cmd==='rename_file').length===3)
  await remote.getByRole('checkbox').check()
  await remote.getByRole('button',{name:'打包',exact:true}).click()
  const packs=await calls('create_ssh_archive')
  assert.equal(packs[0].localDir,'/project')
  assert.equal(packs[1].localDir,null)
  assert.deepEqual(packs[1].names,['assets','index.php','app.php'])
  await page.getByLabel('目录收藏',{exact:true}).click()
  await page.getByRole('button',{name:'收藏当前目录对'}).click()
  await page.getByLabel('关闭对话框').click()
  await page.getByLabel('比较目录',{exact:true}).click()
  const modal = page.locator('dialog')
  await modal.getByRole('button',{name:'开始比较'}).click()
  await modal.getByText('仅远程').waitFor()
  assert.equal(await modal.locator('input[disabled]').count(),2)
  assert.ok((await calls('compare_ssh_directories'))[0].rules.includes('.env'))
  await modal.getByText('new.php',{exact:false}).click()
  await modal.getByRole('button',{name:'增量上传（1）'}).click()
  assert.equal((await calls('upload_ssh_change')).length,0)
  await modal.getByRole('button',{name:'确认上传'}).click()
  await modal.getByText(/上传完成/).waitFor()
  const changes = await calls('upload_ssh_change')
  assert.equal(changes.length,1)
  assert.equal(changes[0].id,'host')
  assert.equal(changes[0].change.path,'src/index.php')
  assert.equal(changes[0].remoteDir,'/www')
  await page.getByLabel('关闭对话框').click()
  const reads = (await calls('list_local_files')).length
  await page.evaluate(()=>window.app.setState({termCwd:{'term-1':'/other'}}))
  await page.waitForFunction(()=>document.querySelector('[data-fm-side=remote] .file-path-input').value==='/other')
  assert.equal((await calls('list_local_files')).length,reads)
  assert.equal(await local.locator('.file-path-input').inputValue(),'/project')
  await page.getByLabel('目录收藏',{exact:true}).click()
  await modal.getByText('/project → /www').click()
  await row(remote,'index.php').waitFor()
  await page.getByLabel('独立窗口').click()
  await remote.waitFor({state:'detached'})
  const url = (await calls('plugin:webview|create_webview_window')).at(-1).options.url
  const detached = await page.context().newPage()
  detached.setDefaultTimeout(5000)
  detached.on('pageerror', e => errors.push(e.message))
  await detached.goto(page.url()+'?'+url.split('?')[1])
  const path = detached.locator('[data-fm-side=remote] .file-path-input')
  await path.fill('/long')
  await path.press('Enter')
  await detached.getByText('item-59').waitFor()
  await detached.getByText('收回面板').click()
  await row(remote,'item-59').waitFor()
  await detached.waitForFunction(()=>window.calls.some(c=>c.cmd==='plugin:window|close'))
  await detached.close()
  const scrollCheck = async panel => {
    const header = panel.locator('.file-list-header')
    const top = (await header.boundingBox()).y
    assert.ok(await panel.locator('.ssh-panel__body').evaluate(el=>{el.scrollTop=800;return el.scrollTop>0}))
    assert.equal((await header.boundingBox()).y,top)
  }
  await scrollCheck(remote)
  await page.getByText('单栏编辑').click()
  const single = page.locator('.file-panel')
  await row(single,'item-59').waitFor()
  await page.evaluate(()=>document.documentElement.dataset.colorScheme='light')
  await scrollCheck(single)
  await single.getByLabel('调整修改时间列宽').press('ArrowLeft')
  assert.equal(await single.locator('.file-row__date').first().evaluate(el=>el.offsetWidth),120)
  await single.locator('[data-tip="全功能窗口"]').click()
  await single.waitFor({state:'detached'})
  const singleUrl = (await calls('plugin:webview|create_webview_window')).at(-1).options.url
  const popup = await context.newPage()
  popup.setDefaultTimeout(5000)
  await popup.goto(page.url()+'?'+singleUrl.split('?')[1])
  await popup.getByText('item-59').waitFor()
  await popup.getByText('收回面板').click()
  await row(single,'item-59').waitFor()
  assert.equal(await single.locator('.file-row__date').first().evaluate(el=>el.offsetWidth),120)
  await popup.waitForFunction(()=>window.calls.some(c=>c.cmd==='plugin:window|close'))
  await popup.close()
  await page.evaluate(()=>window.app.setState({activeTabId:null,tabs:[]}))
  await page.locator('.ssh-side-panel').waitFor({state:'detached'})
  assert.deepEqual(errors,[])
  console.log('PASS sticky headers, resizing, single and dual window return, docking, preview, select all, archive, drag both ways and confirmed move, bookmarks and incremental upload (mock IPC)')
} finally {
  await browser?.close()
  await server.close()
}
