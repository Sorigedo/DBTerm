// 使用真实退出守卫与确认弹窗，模拟 macOS 退出事件和 Tauri 窗口命令。
import assert from 'node:assert/strict'
import { createServer } from 'vite'
import react from '@vitejs/plugin-react'
const { chromium } = await import(process.env.DBTERM_PLAYWRIGHT_MODULE || 'playwright')
const server = await createServer({
  configFile: false, plugins: [react(), {
    name: 'quit-guard-test',
    resolveId(id) { if (id === '/__quit-deps.js') return id },
    load(id) {
      if (id === '/__quit-deps.js') return "import React from 'react'; import {createRoot} from 'react-dom/client'; export {React,createRoot}"
    },
  }], server: { hmr:false, host: '127.0.0.1', port: 0 },
})
let browser
try {
  await server.listen()
  browser = await chromium.launch({executablePath: process.env.DBTERM_TEST_CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
  const page = await browser.newPage()
  await page.route('**/__quit', route => route.fulfill({contentType:'text/html',body:'<div id="root"></div>'}))
  await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__quit')
  await page.evaluate(async () => {
    window.calls = []
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label:'main' } },
      transformCallback(fn) { window.quit = fn; return 1 },
      async invoke(cmd, args) {
        if (cmd === 'plugin:event|listen' && args.event === 'app:quit-requested') return 1
        if (['show_quit_confirmation','confirm_app_exit'].includes(cmd)) window.calls.push(cmd)
        if (window.failFocus && cmd === 'show_quit_confirmation') throw Error('模拟唤起失败')
      }
    }
    const { React, createRoot } = await import('/__quit-deps.js')
    const { default: QuitGuard } = await import('/src/components/QuitGuard.tsx')
    const { default: ConfirmDialog } = await import('/src/components/ConfirmDialog.tsx')
    const { useAppStore } = await import('/src/stores/appStore.ts')
    window.app = useAppStore
    useAppStore.setState({tabs:[{type:'query',title:'查询1',dirty:true}]})
    createRoot(document.querySelector('#root')).render(React.createElement(React.Fragment,null,
      React.createElement(QuitGuard), React.createElement(ConfirmDialog)))
  })
  await page.waitForFunction(() => !!window.quit)
  const quit = () => page.evaluate(() => window.quit({event:'app:quit-requested'}))
  const dialog = page.locator('.cdlg-box')
  await quit()
  await dialog.waitFor()
  await quit()
  await page.waitForFunction(() => window.calls.length === 2)
  assert.deepEqual(await page.evaluate(() => window.calls), ['show_quit_confirmation','show_quit_confirmation'])
  assert.equal(await dialog.count(),1)
  await page.getByText('取消').click()
  await page.evaluate(() => { window.failFocus = true })
  await quit()
  await dialog.waitFor()
  await page.getByText('仍要退出').click()
  await page.waitForFunction(() => window.calls.length === 4)
  assert.deepEqual(await page.evaluate(() => window.calls.slice(2)), ['show_quit_confirmation','confirm_app_exit'])
  await page.evaluate(() => { window.app.setState({tabs:[{type:'ssh'}]}); window.calls=[] })
  await quit()
  await page.waitForFunction(() => window.calls.length > 0)
  assert.deepEqual(await page.evaluate(() => window.calls), ['confirm_app_exit'])
  console.log('PASS 退出确认、重复唤起、取消、激活失败及无修改直接退出（模拟 IPC）')
} finally {
  await browser?.close()
  await server.close()
}
