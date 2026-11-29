import assert from 'node:assert/strict';
import {createServer} from 'vite';
import react from '@vitejs/plugin-react';
import ts from 'typescript';
import {mkdtemp,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
const {chromium}=await import(process.env.DBTERM_PLAYWRIGHT_MODULE||'playwright');
const root=fileURLToPath(new URL('../../',import.meta.url));
const fixture=await mkdtemp(join(tmpdir(),'dbterm-tools-current-'));
const entry=[
"import React,{useState}from'react';import{createRoot}from'react-dom/client';",
"import ToolDirectory from'/src/components/Tools/ToolDirectory.tsx';import ToolsLauncher from'/src/components/Tools/ToolsLauncher.tsx';import ToolPage from'/src/components/Tools/ToolPage.tsx';import{TOOLS}from'/src/components/Tools/catalog.tsx';import'/src/index.css';import'/src/components/Tools/tools-layout.css';",
"function Fixture(){const[active,setActive]=useState(null);const[launcher,setLauncher]=useState(false);window.showLauncher=setLauncher;window.mountTool=setActive;window.openFixtureTool=tab=>{window.openedTools.push(tab.toolId);setActive(tab.toolId)};window.toolIds=TOOLS.map(t=>t.id);return <div style={{height:'100vh',display:'flex',flexDirection:'column'}}>{launcher&&<ToolsLauncher onClose={()=>setLauncher(false)}/>}<button onClick={()=>setActive(null)} style={{flexShrink:0,height:30}}>返回工具目录</button><div style={{flex:1,minHeight:0}}>{active?<ToolPage key={active} toolId={active}/>:<div className='tools-home'><ToolDirectory gridClassName='tools-grid'/></div>}</div></div>}",
"window.openedTools=[];createRoot(document.getElementById('root')).render(<Fixture/>);window.fixtureReady=true;"
].join('\n');
const store="export const useAppStore=()=>({});useAppStore.subscribe=()=>()=>{};useAppStore.getState=()=>({tabs:[],setActiveTab:()=>{},openTab:tab=>window.openFixtureTool(tab)});";
const html='<html><body><div id=root></div><script type=module src=/__tools-current.tsx></script></body></html>';
const server=await createServer({root,configFile:false,cacheDir:join(fixture,'cache'),plugins:[{name:'tools-current-fixture',enforce:'pre',configureServer(s){s.middlewares.use(async(req,res,next)=>{if(req.url==='/__tools-current'){res.setHeader('Content-Type','text/html');res.end(await s.transformIndexHtml('/__tools-current',html));}else next();});},resolveId(id){if(id==='/__tools-current.tsx')return '\0tools-current-fixture.tsx';if(/(?:^|\/)stores\/appStore(?:\.tsx?)?$/.test(id))return '\0tools-current-store';},load(id){if(id==='\0tools-current-fixture.tsx')return ts.transpileModule(entry,{compilerOptions:{jsx:ts.JsxEmit.ReactJSX,target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText;if(id==='\0tools-current-store')return store;}},react()],server:{host:'127.0.0.1',port:0}});
let browser;
try{
 await server.listen();browser=await chromium.launch({executablePath:process.env.DBTERM_TEST_CHROME||'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',headless:true});
 const page=await browser.newPage({viewport:{width:1120,height:900},timezoneId:'Asia/Shanghai'});const errors=[];page.on('pageerror',e=>errors.push(e.message));
 await page.addInitScript(()=>{window.calls=[];window.pdfWrites=[];window.savedDownloads=[];Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.fixtureClipboard=text}}});const nativeClick=HTMLAnchorElement.prototype.click;HTMLAnchorElement.prototype.click=function(){if(this.download){window.savedDownloads.push(this.download);return;}return nativeClick.call(this)};window.selectedOutput='/tmp/文档导出回归.pdf';window.selectedDocument='/tmp/dbterm-fixture.pdf';window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:'fixture'},currentWebview:{label:'fixture'}},transformCallback:()=>1,invoke:async(command,args={},options={})=>{if(command==='write_document_pdf'){const bytes=args instanceof ArrayBuffer?new Uint8Array(args):ArrayBuffer.isView(args)?new Uint8Array(args.buffer,args.byteOffset,args.byteLength):null;if(!bytes)throw Error('PDF payload is not binary');const headers=new Headers(options.headers);const encoded=headers.get('x-dbterm-output-path');const path=new TextDecoder().decode(Uint8Array.from(atob(encoded||''),c=>c.charCodeAt(0)));const data=new TextDecoder('latin1').decode(bytes);window.pdfWrites.push({path,size:bytes.byteLength,header:data.slice(0,5),pages:(data.match(/\/Type\s*\/Page\b/g)||[]).length});return;}window.calls.push({command,args});if(command==='plugin:event|listen')return 1;if(command==='plugin:event|unlisten')return;if(command==='plugin:dialog|open')return window.selectedDocument;if(command==='plugin:dialog|save')return window.selectedOutput;if(command==='read_local_file')return '# 原生 Markdown\n\n正文';if(command==='document_converter_probe')return{available:true,path:'/fixture/soffice',message:'fixture'};if(command==='convert_document_file')return{path:args.outputPath,engine:'fixture'};throw Error('Unexpected fixture IPC: '+command);}};});
 await page.goto('http://127.0.0.1:'+server.httpServer.address().port+'/__tools-current');await page.waitForFunction(()=>window.fixtureReady&&window.mountTool);
 // Validate the real portal launcher at desktop, narrow and short viewport sizes.
 for(const [width,height] of [[1120,900],[700,700],[430,880],[1120,420]]){
  await page.setViewportSize({width,height});await page.evaluate(()=>window.showLauncher(true));
  const modal=page.getByRole('dialog');await modal.waitFor();await modal.evaluate(async element=>{await Promise.all(element.getAnimations().map(animation=>animation.finished))});
  const bounds=await modal.boundingBox();assert.ok(bounds.x>=0&&bounds.y>=0&&bounds.x+bounds.width<=width+1&&bounds.y+bounds.height<=height+1,'launcher fits viewport');
  if(width===1120)assert.ok(bounds.width<=842,'launcher width stays compact');
  assert.equal(await modal.locator('input').count(),0,'no directory search');
  assert.ok((await modal.locator('.tool-card').first().boundingBox()).height>=(width<=440?88:108)-1,'cards have comfortable row height at '+width);
  await modal.getByRole('button',{name:'随机生成，2 个工具',exact:true}).click();assert.equal(await modal.locator('.tool-card').count(),2);
  assert.ok((await modal.locator('.tool-card').first().boundingBox()).height>=(width<=440?88:108)-1,'secondary category preserves row height at '+width);
  await modal.getByRole('button',{name:'返回全部',exact:true}).click();assert.equal(await modal.locator('.tool-card').count(),11);
  if(width===1120&&height===900)await page.screenshot({path:'/tmp/dbterm-launcher-layout-wide.png'});
  if(width===430)await page.screenshot({path:'/tmp/dbterm-launcher-layout-narrow.png'});
  await page.keyboard.press('Escape');await modal.waitFor({state:'detached'});
 }
 await page.setViewportSize({width:1120,height:900});
 const directory=()=>page.locator('.tool-directory');const cards=()=>directory().locator('.tool-card');await cards().first().waitFor();assert.equal(await cards().count(),11);
 for(const[title,count]of[['文本工具',3],['编码转换',2],['随机生成',2]]){await directory().getByRole('button',{name:title+'，'+count+' 个工具',exact:true}).click();assert.equal(await cards().count(),count,title);await directory().getByRole('button',{name:'返回全部',exact:true}).click();assert.equal(await cards().count(),11);}
 await directory().getByRole('button',{name:'编码转换，2 个工具',exact:true}).click();await cards().filter({hasText:'Base64'}).click();await page.locator('.tool-page--base64').waitFor();assert.equal(await page.evaluate(()=>window.openedTools.at(-1)),'base64');assert.equal(await page.locator('.tool-directory__search').count(),0);
 const ids=await page.evaluate(()=>window.toolIds);assert.equal(ids.length,15);for(const id of ids){await page.evaluate(value=>window.mountTool(value),id);await page.locator('.tool-page--'+id+' .tool-page__header h1').waitFor();}
 // Side-by-side diff uses real MergeView, including aligned insertions and inline edits.
 await page.evaluate(()=>window.mountTool('diff'));await page.locator('.text-diff-tool').waitFor();
 const leftDiff=page.locator('.text-diff-editors .cm-merge-a .cm-content');
 const rightDiff=page.locator('.text-diff-editors .cm-merge-b .cm-content');
 await page.getByLabel('打开原始文件',{exact:true}).setInputFiles({name:'before.txt',mimeType:'text/plain',buffer:Buffer.from('第一行\n相同内容\n末尾内容')});
 await page.getByLabel('打开修改后文件',{exact:true}).setInputFiles({name:'after.txt',mimeType:'text/plain',buffer:Buffer.from('第一行\n新增加的一行\n相同内容\n末尾内容')});
 await page.waitForFunction(()=>document.querySelector('.text-diff-status')?.textContent==='1 处差异');
 assert.equal(await page.locator('.cm-mergeView').count(),1);
 assert.equal(await page.locator('.cm-merge-b .cm-changedLine').count(),1,'insertion does not mark all following lines as different');
 await page.getByRole('button',{name:'下一个',exact:true}).click();assert.equal(await page.locator('.text-diff-status').innerText(),'1 / 1 处差异');
 await page.getByRole('button',{name:'上一个',exact:true}).click();
 await rightDiff.fill('第一行\n新增加的一行\n相同文字\n末尾内容');
 await page.waitForFunction(()=>!!document.querySelector('.cm-merge-b .cm-changedText'));
 assert.ok(await page.locator('.cm-merge-b .cm-changedText').count(),'word changes have inline highlighting');
 await rightDiff.click();await page.keyboard.press('ControlOrMeta+f');
 const diffSearch=page.locator('.cm-merge-b .cm-search');await diffSearch.waitFor();
 await diffSearch.locator('input[name=search]').fill('内容');
 await diffSearch.getByRole('button',{name:'下一个',exact:true}).click();await diffSearch.getByRole('button',{name:'上一个',exact:true}).click();
 assert.equal(await page.locator('.cm-merge-a .cm-search').count(),0,'search belongs to focused side');
 await page.keyboard.press('Escape');
 await page.locator('.text-diff-footer').getByRole('button',{name:'复制',exact:true}).click();
 await page.waitForFunction(()=>window.fixtureClipboard?.includes('+ 新增加的一行'));
 assert.ok(await page.evaluate(()=>window.fixtureClipboard.includes('- 相同内容')&&window.fixtureClipboard.includes('+ 相同文字')),'copied report includes original and changed text');
 await page.locator('.text-diff-footer').getByRole('button',{name:'保存本地',exact:true}).click();assert.ok(await page.evaluate(()=>window.savedDownloads.includes('diff.txt')));
 await page.setViewportSize({width:1200,height:900});await page.screenshot({path:'/tmp/dbterm-text-diff-wide.png',fullPage:true});
 await page.setViewportSize({width:430,height:880});assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),'narrow diff stays inside window');await page.screenshot({path:'/tmp/dbterm-text-diff-narrow.png',fullPage:true});
 await page.setViewportSize({width:1120,height:900});
 await page.locator('.text-diff-footer').getByRole('button',{name:'清空',exact:true}).click();
 await page.waitForFunction(()=>document.querySelector('.text-diff-status')?.textContent==='打开文件或粘贴文本进行对比');
 assert.equal(await leftDiff.locator('.cm-line').evaluate(element => element.textContent.replace('打开文件，或在此粘贴、编辑文本…', '').trim()),'');assert.equal(await rightDiff.locator('.cm-line').evaluate(element => element.textContent.replace('打开文件，或在此粘贴、编辑文本…', '').trim()),'');assert.equal(await page.locator('.text-diff-editors .cm-changedLine,.text-diff-editors .cm-changedText').count(),0,'clear removes differences');
 await page.evaluate(()=>window.mountTool('json'));await page.locator('.tool-page--json').waitFor();
 assert.equal(await page.locator('.cm-mergeView').count(),0,'unmount removes merge editors');
 await page.evaluate(()=>window.mountTool('diff'));await page.locator('.text-diff-tool').waitFor();assert.equal(await page.locator('.cm-mergeView').count(),1,'remount owns exactly one MergeView');
 await page.evaluate(()=>window.mountTool('timestamp'));await page.getByRole('textbox',{name:'Unix 时间戳',exact:true}).fill('1795918821928');await page.getByRole('checkbox',{name:'显示毫秒',exact:true}).check();const timestampValue=await page.getByRole('textbox',{name:'Unix 时间戳',exact:true}).inputValue();await page.getByRole('combobox',{name:'时间戳单位',exact:true}).selectOption('seconds');assert.equal(Number(await page.getByRole('textbox',{name:'Unix 时间戳',exact:true}).inputValue())*1000,Number(timestampValue));await page.getByRole('combobox',{name:'时间戳单位',exact:true}).selectOption('milliseconds');
 const utc=()=>page.locator('.timestamp-zone-row').filter({has:page.locator('.timestamp-zone-name > span',{hasText:/^UTC$/})});const utcFull=new Date(1795918821928).toISOString().replace('T',' ').replace('Z','');assert.ok((await utc().innerText()).includes(utcFull),'precise millisecond UTC');
 await page.getByRole('button',{name:'选择展示时区',exact:true}).click();await page.getByRole('textbox',{name:'搜索时区',exact:true}).fill('Asia/Tokyo');await page.locator('.timestamp-zone-options button').filter({hasText:'Asia/Tokyo'}).click();await page.getByRole('button',{name:'完成',exact:true}).click();assert.equal(await page.locator('.timestamp-zone-row').filter({hasText:'Asia/Tokyo'}).count(),1);
 await page.getByRole('checkbox',{name:'显示秒',exact:true}).uncheck();assert.ok((await utc().innerText()).includes(utcFull.slice(0,16)));assert.ok(!(await utc().innerText()).includes(utcFull));assert.ok((await page.locator('.timestamp-values').innerText()).includes('1795918821928'),'precision preserves epoch');
 await page.getByRole('button',{name:'时间转时间戳',exact:true}).click();await page.getByRole('button',{name:'选择输入时区',exact:true}).click();await page.getByRole('textbox',{name:'搜索时区',exact:true}).fill('Asia/Shanghai');await page.locator('.timestamp-zone-options button').filter({hasText:'Asia/Shanghai'}).click();
 const beijing=new Date(1795918821928+8*3600000).toISOString().replace('T',' ').replace('Z','');await page.getByRole('textbox',{name:'日期时间',exact:true}).fill(beijing);assert.ok((await page.locator('.timestamp-values').innerText()).includes('1795918821928'),'Beijing roundtrip');
 await page.getByRole('button',{name:'选择输入时区',exact:true}).click();await page.getByRole('textbox',{name:'搜索时区',exact:true}).fill('UTC');await page.locator('.timestamp-zone-options button').filter({hasText:/UTC/}).first().click();await page.getByRole('textbox',{name:'日期时间',exact:true}).fill(utcFull);assert.ok((await page.locator('.timestamp-values').innerText()).includes('1795918821928'),'UTC roundtrip');
 await page.evaluate(()=>window.mountTool('documentConvert'));await page.locator('.docflow-picker').waitFor();assert.ok((await page.locator('.docflow-support').innerText()).includes('Word / TXT'));assert.equal(await page.locator('.mdpdf-export-host').count(),0);assert.equal(await page.locator('.docflow-targets').count(),0);
 await page.locator('input[type=file]').setInputFiles({name:'acceptance.md',mimeType:'text/markdown',buffer:Buffer.from('# 测试文档\n\n原始正文')});await page.locator('.docconvert-text-editor textarea').fill('# 编辑后的文档\n\n保留编辑能力');assert.equal(await page.locator('.docconvert-text-editor textarea').inputValue(),'# 编辑后的文档\n\n保留编辑能力');assert.equal(await page.locator('.mdpdf-export-host').count(),0);assert.equal(await page.locator('.docflow-advanced').getAttribute('open'),null);await page.locator('.docflow-advanced summary').click();await page.getByText('首页标题',{exact:true}).waitFor();assert.ok(await page.getByText('水印文字',{exact:true}).isVisible());
 // Real jsPDF/html2canvas rendering; only the final native disk write is mocked.
 const pdfText='# 导出回归\n\n'+Array.from({length:22},(_,i)=>'## 第 '+(i+1)+' 节\n\n实际渲染正文，保留中文、分页与排版。This verifies real canvas PDF export.').join('\n\n');
 await page.locator('.docconvert-text-editor textarea').fill(pdfText);
 await page.getByText('水印',{exact:true}).locator('..').getByRole('checkbox').check();
 await page.getByText('水印文字',{exact:true}).locator('..').locator('input').fill('回归测试');
 for(let pass=1;pass<=2;pass++){
  await page.getByRole('button',{name:'开始转换',exact:true}).click();
  await page.waitForFunction(count=>window.pdfWrites.length===count,pass,{timeout:120000});
  await page.getByRole('button',{name:'开始转换',exact:true}).waitFor();
  await page.waitForFunction(()=>document.querySelectorAll('.mdpdf-export-host,.mdpdf-document--paged').length===0);
  const output=await page.evaluate(()=>window.pdfWrites.at(-1));assert.equal(output.header,'%PDF-');assert.equal(output.path,'/tmp/文档导出回归.pdf');assert.ok(output.size>10000,'real PDF has content');assert.ok(output.pages>=2,'real PDF spans at least two pages');
  console.log('PDF export '+pass+': '+JSON.stringify(output));
 }
 await page.evaluate(()=>{window.selectedOutput='/tmp/dbterm-fixture-output.txt'});
 await page.getByRole('button',{name:'更换文件',exact:true}).click();await page.locator('.docflow-source__name strong').filter({hasText:'dbterm-fixture.pdf'}).waitFor();assert.equal(await page.locator('.docflow-targets button').count(),2);assert.equal(await page.locator('.docconvert-text-editor').count(),0);assert.equal(await page.locator('.mdpdf-export-host').count(),0);await page.locator('.docflow-targets button').filter({hasText:'TXT 文本'}).click();assert.ok((await page.locator('.docflow-format-note').first().innerText()).includes('OCR'));await page.getByRole('button',{name:'开始转换',exact:true}).click();await page.locator('.docflow-complete').waitFor();assert.equal(await page.evaluate(()=>window.calls.find(c=>c.command==='convert_document_file')?.args.outputFormat),'txt');
 await page.setViewportSize({width:430,height:880});const noOverflow=async label=>assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth+1),label+' horizontal overflow');await noOverflow('document');await page.screenshot({path:'/tmp/dbterm-tools-current.png',fullPage:true});await page.evaluate(()=>window.mountTool('timestamp'));await page.locator('.timestamp-tool').waitFor();await noOverflow('timestamp');await page.getByRole('button',{name:'返回工具目录',exact:true}).click();await cards().first().waitFor();await noOverflow('directory');
 assert.deepEqual(errors,[]);console.log('PASS eleven entries, three groups, fifteen detail IDs, category navigation and responsive launcher, timestamp UTC/Beijing/precision, document matrix/edit/native PDF targets, repeated real multipage PDF exports with binary UTF8 path, and narrow layouts; mocked native IPC only.');
}finally{await browser?.close();await server.close();await rm(fixture,{recursive:true,force:true});}
