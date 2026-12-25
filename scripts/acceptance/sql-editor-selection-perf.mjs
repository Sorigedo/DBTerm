import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import react from '@vitejs/plugin-react';

const { chromium, webkit } = await import(process.env.DBTERM_PLAYWRIGHT_MODULE || 'playwright');
const browserType = process.env.DBTERM_BROWSER === 'webkit' ? webkit : chromium;
const root = fileURLToPath(new URL('../../', import.meta.url));
const fixture = await mkdtemp(join(tmpdir(), 'dbterm-sql-selection-'));
const pasteFixture = process.env.SQL_SELECTION_PASTE === '1';
const fixtureLines = Number(process.env.SQL_SELECTION_FIXTURE_LINES || (pasteFixture ? 800 : 20000));
const drawSelection = process.env.SQL_EDITOR_DRAW_SELECTION !== '0';
const sql = Array.from({ length: fixtureLines }, (_, index) => {
  const line = index + 1;
  return pasteFixture || line % 7 === 0
    ? `  select x.orderid, x.skuid, x.addtime from xmg_orders_sku x where x.addtime >= subdate(CURDATE(), interval ${line} day) and x.d_type in (8, 11) group by x.orderid, x.skuid order by x.addtime desc;`
    : `-- SQL selection fixture line ${line}: verify drag updates remain responsive`;
}).join('\n');
const entry = `import React from 'react';import{createRoot}from'react-dom/client';import Editor from'/src/components/SqlEditor/index.tsx';import{useAppStore}from'/src/stores/appStore.ts';import{useQueryStore}from'/src/stores/queryStore.ts';import{EditorView}from'@codemirror/view';import'/src/index.css';useAppStore.setState({connections:[{id:'fixture',name:'fixture',type:'sqlite',filePath:':memory:',useSsl:false,createdAt:0,updatedAt:0}],tabs:[{id:'query-fixture',connectionId:'fixture',type:'query',title:'test',meta:{schema:'main'}}],activeTabId:'query-fixture',activeAId:'query-fixture'});useQueryStore.setState({sqls:{'query-fixture':${JSON.stringify(pasteFixture ? '' : sql)}}});window.__editorView=()=>EditorView.findFromDOM(document.querySelector('.cm-editor'));window.__editorUpdates=[];const original=EditorView.prototype.update;EditorView.prototype.update=function(updates){const start=performance.now();try{return original.call(this,updates)}finally{const list=Array.isArray(updates)?updates:[updates];window.__editorUpdates.push({duration:performance.now()-start,selection:list.some(update=>update.selection!==undefined),doc:list.some(update=>update.docChanged)});}};createRoot(document.getElementById('root')).render(React.createElement(Editor,{tabId:'query-fixture',connectionId:'fixture',connType:'sqlite'}));`;
const html = '<html><body><div id="root" style="height:900px"></div><script type="module" src="/__selection.tsx"></script></body></html>';
const plugin = {
  name: 'sql-editor-selection-perf',
  enforce: 'pre',
  transform(code, id) {
    if (!id.replaceAll('\\', '/').includes('/src/components/SqlEditor/index.tsx')) return null;
    if (drawSelection) return null;
    const transformed = code.replace('allowMultipleSelections: false, indentOnInput: true,', 'allowMultipleSelections: false, drawSelection: false, indentOnInput: true,');
    if (transformed === code) throw new Error(`Could not disable selection layer in ${id}`);
    return transformed;
  },
  configureServer(server) {
    server.middlewares.use(async (req, res, next) => {
      if (req.url !== '/__selection') return next();
      res.setHeader('Content-Type', 'text/html');
      res.end(await server.transformIndexHtml('/__selection', html));
    });
  },
  resolveId(id) { return id === '/__selection.tsx' ? '\0sql-editor-selection-perf' : null; },
  load(id) { return id === '\0sql-editor-selection-perf' ? entry : null; },
};
const server = await createServer({
  root,
  configFile: false,
  cacheDir: join(fixture, 'vite'),
  plugins: [react(), plugin],
  server: { host: '127.0.0.1', port: 0 },
});
let browser;
try {
  await server.listen();
  browser = await browserType.launch({
    ...(browserType === chromium ? { executablePath: process.env.DBTERM_TEST_CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' } : {}),
    headless: true,
  });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  if (browserType === chromium) await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(() => {
    window.__longTasks = [];
    new PerformanceObserver(entries => {
      for (const entry of entries.getEntries()) window.__longTasks.push({ duration: entry.duration, startTime: entry.startTime });
    }).observe({ type: 'longtask', buffered: true });
    window.__frameGaps = [];
    window.__dragging = false;
    let previous = performance.now();
    const sample = now => { window.__frameGaps.push({ gap: now - previous, at: now, dragging: window.__dragging }); previous = now; requestAnimationFrame(sample); };
    requestAnimationFrame(sample);
    window.__selectionChanges = [];
    document.addEventListener('selectionchange', () => window.__selectionChanges.push(performance.now()));
    window.__copiedText = '';
    document.addEventListener('copy', event => { window.__copiedText = event.clipboardData?.getData('text/plain') ?? ''; });
    window.__selectAllFrameMs = null;
    document.addEventListener('keydown', event => {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'a') return;
      window.__selectAllStarted = performance.now();
      window.__selectAllFrameMs = null;
      requestAnimationFrame(() => { window.__selectAllFrameMs = performance.now() - window.__selectAllStarted; });
    }, true);
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      unregisterCallback: () => {},
      metadata: { currentWindow: { label: 'fixture' }, currentWebview: { label: 'fixture' } },
      invoke: async command => {
        if (command === 'plugin:event|listen') return 1;
        if (command === 'plugin:event|unlisten' || command === 'plugin:window|set_theme') return;
        if (['list_tables', 'list_routines', 'table_columns'].includes(command)) return [];
        if (command === 'schema_columns') return {};
        throw new Error(`Unexpected IPC ${command}`);
      },
    };
  });
  await page.goto(`http://127.0.0.1:${server.httpServer.address().port}/__selection`);
  if (pasteFixture) {
    await page.locator('.cm-content').click();
    const pasteFrameMs = await page.evaluate(text => {
      const start = performance.now();
      const data = new DataTransfer();
      data.setData('text/plain', text);
      window.__editorView().contentDOM.dispatchEvent(new ClipboardEvent('paste', {
        clipboardData: data, bubbles: true, cancelable: true,
      }));
      return new Promise(resolve => requestAnimationFrame(() => resolve(performance.now() - start)));
    }, sql);
    await page.keyboard.press('Meta+A');
    await page.keyboard.press('Meta+C');
    assert.equal(await page.evaluate(text => window.__copiedText === text, sql), true, 'paste and immediate select-all must preserve SQL');
    await page.keyboard.press('Meta+Home');
    await page.waitForFunction(() => window.__editorView().scrollDOM.scrollTop === 0);
    console.log(JSON.stringify({ fixtureLines, pasteFrameMs }));
  }
  await page.locator('.cm-line').nth(20).waitFor();
  const lines = page.locator('.cm-line');
  const first = await lines.nth(12).boundingBox();
  const last = await lines.nth(pasteFixture ? 48 : 69).boundingBox();
  assert.ok(first && last, 'fixture selection lines must be visible');
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const before = await page.evaluate(() => ({ frames: window.__frameGaps.length, updates: window.__editorUpdates.length }));
  await page.mouse.move(first.x + 8, first.y + first.height / 2);
  await page.evaluate(() => { window.__dragging = true; window.__dragStarted = performance.now(); });
  await page.mouse.down();
  await page.mouse.move(last.x + Math.min(last.width - 4, 900), last.y + last.height / 2, { steps: 48 });
  await page.mouse.up();
  await page.evaluate(() => { window.__dragEnded = performance.now(); });
  const metrics = await page.evaluate(({ beforeFrames, beforeUpdates }) => {
    window.__dragging = false;
    const frames = window.__frameGaps.slice(beforeFrames);
    const dragFrames = frames.filter(frame => frame.dragging);
    const updates = window.__editorUpdates.slice(beforeUpdates);
    const view = window.__editorView();
    return {
      selectedCharacters: window.getSelection()?.toString().length ?? 0,
      editorSelectionCharacters: view ? view.state.selection.main.to - view.state.selection.main.from : 0,
      customSelectionLayer: !!document.querySelector('.cm-selectionLayer'),
      dragMatchesEditorState: (window.getSelection()?.toString().length ?? 0) === (view?.state.selection.main.to - view?.state.selection.main.from),
      dragDurationMs: performance.now() - window.__dragStarted,
      maxFrameGapMs: Math.max(0, ...frames.map(frame => frame.gap)),
      maxDragFrameGapMs: Math.max(0, ...dragFrames.map(frame => frame.gap)),
      dragFrameGapsOver32Ms: dragFrames.filter(frame => frame.gap > 32).map(frame => Math.round(frame.gap)),
      dragLongTasks: window.__longTasks.filter(task => task.startTime < window.__dragEnded && task.startTime + task.duration > window.__dragStarted),
      selectionChangeCount: window.__selectionChanges.length,
      selectionUpdates: updates.filter(update => update.selection).length,
      maxSelectionUpdateMs: Math.max(0, ...updates.filter(update => update.selection).map(update => update.duration)),
      totalUpdateMs: updates.reduce((sum, update) => sum + update.duration, 0),
    };
  }, { beforeFrames: before.frames, beforeUpdates: before.updates });
  console.log(JSON.stringify({ ...metrics, pageErrors: errors }));
  assert.deepEqual(errors, []);
  assert.ok(metrics.selectedCharacters > 1000, 'drag must select a substantial SQL range');
  assert.ok(metrics.editorSelectionCharacters > 1000, 'CodeMirror must track the multi-line selection');
  assert.equal(metrics.customSelectionLayer, drawSelection, 'selection layer must match the selected test mode');
  await page.keyboard.press('Meta+C');
  const copiedText = await page.evaluate(async () => window.__copiedText || navigator.clipboard.readText());
  const copiedMatchesNativeSelection = copiedText === await page.evaluate(() => window.getSelection()?.toString() ?? '');

  await page.locator('.cm-content').click();
  const beforeSelectAll = await page.evaluate(() => ({ updates: window.__editorUpdates.length, longTasks: window.__longTasks.length }));
  await page.keyboard.press('Meta+A');
  await page.waitForFunction(() => window.__selectAllFrameMs !== null);
  const selectAll = await page.evaluate(({ beforeUpdates, beforeLongTasks }) => {
    const view = window.__editorView();
    const updates = window.__editorUpdates.slice(beforeUpdates);
    const longTasks = window.__longTasks.slice(beforeLongTasks);
    return {
      selectedCharacters: window.getSelection()?.toString().length ?? 0,
      editorSelectionCharacters: view ? view.state.selection.main.to - view.state.selection.main.from : 0,
      documentCharacters: view?.state.doc.length ?? 0,
      frameMs: window.__selectAllFrameMs,
      longTasks,
      selectionUpdates: updates.filter(update => update.selection).length,
      totalUpdateMs: updates.reduce((sum, update) => sum + update.duration, 0),
    };
  }, { beforeUpdates: beforeSelectAll.updates, beforeLongTasks: beforeSelectAll.longTasks });
  assert.equal(selectAll.editorSelectionCharacters, selectAll.documentCharacters, 'Meta+A must select the complete SQL document');
  await page.keyboard.press('Meta+C');
  const copiedAll = await page.evaluate(async () => window.__copiedText || navigator.clipboard.readText());
  assert.equal(copiedAll.length, selectAll.documentCharacters, 'copy after Meta+A must include the complete SQL document');
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({ fixtureLines, ...metrics, copiedMatchesNativeSelection, selectAll, copiedAllCharacters: copiedAll.length, drawSelection, browser: process.env.DBTERM_BROWSER || 'chromium' }));
} finally {
  await browser?.close();
  await server.close();
  await rm(fixture, { recursive: true, force: true });
}
