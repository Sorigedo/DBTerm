// Real production SSH transport and Terminal, isolated from user configuration.
import {build, preview} from 'vite';
import react from '@vitejs/plugin-react';
import {mkdtemp, writeFile, readFile, rm, readdir} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawn, execFileSync} from 'node:child_process';
const dir = await mkdtemp(join(tmpdir(), 'dbterm-ssh-native-'));
const extendedLifecycle = process.env.DBTERM_SSH_LIFECYCLE_LONG === '1';
const entry = await readFile('scripts/acceptance/ssh-native-memory.fixture.tsx', 'utf8');
const plugin = {name:'ssh-memory', enforce:'pre',
  resolveId(id) {if(id === '/__ssh_memory.tsx') return '\0ssh-memory';},
  load(id) {if(id === '\0ssh-memory') return entry;},
  transform(code, id) {
    if(id.endsWith('/@tauri-apps/api/core.js')) return code.replace('return window.__TAURI_INTERNALS__.invoke(cmd, args, options);', 'return window.fixtureInvoke(cmd, args, options);');
    if(id.endsWith('/src/components/Terminal/index.tsx')) return code.replace('xtermRef.current = xterm', 'xtermRef.current = xterm; window.fixtureTerminal = xterm; window.fixtureTrackTerminal(xterm)').replace('feedServerOutput(decodeSshOutput(ev.payload.data))', '{ const bytes = decodeSshOutput(ev.payload.data); window.fixtureReceive(bytes); feedServerOutput(bytes) }').replace('feedServerOutput(new Uint8Array(data))', '{ const bytes = new Uint8Array(data); window.fixtureReceive(bytes); feedServerOutput(bytes) }');
  }
};
const processes = () => execFileSync('/bin/ps', ['-axo','pid=,ppid=,rss=,comm='], {encoding:'utf8'}).trim().split('\n').map(line => {
  const match = line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+(.+)$/);
  return match && {pid:+match[1], ppid:+match[2], rssKiB:+match[3], command:match[4]};
}).filter(Boolean);
let server, child;
try {
  await build({root:process.cwd(),configFile:false,plugins:[react(),plugin],esbuild:{minifyWhitespace:true,minifyIdentifiers:false,minifySyntax:false},build:{outDir:dir,minify:'esbuild',rollupOptions:{input:'/__ssh_memory.tsx',output:{entryFileNames:'entry.js'}}},logLevel:'error'});
  const css=(await readdir(join(dir,'assets'))).filter(file=>file.endsWith('.css'));
  await writeFile(join(dir,'index.html'), '<html><head>'+css.map(file=>'<link rel="stylesheet" href="/assets/'+file+'">').join('')+'</head><body style="margin:0"><div id="root" style="height:780px"></div><script type="module" src="/entry.js"></script></body></html>');
  const html=await readFile(join(dir,'index.html'),'utf8');
  await writeFile(join(dir,'index.html'),html.replace('/entry.js','/boot.js'));
  await writeFile(join(dir,'boot.js'),"const send=message=>window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message});window.addEventListener('error',e=>send('early error '+e.message));window.addEventListener('unhandledrejection',e=>send('early rejection '+String(e.reason)));send('boot');import('/entry.js').then(()=>send('entry imported')).catch(e=>send('import failed '+e.stack));");
  server=await preview({root:process.cwd(),configFile:false,build:{outDir:dir},preview:{host:'127.0.0.1',port:0}});
  const before=new Set(processes().map(process=>process.pid));
  const owned=new Set();
  const code=await new Promise((resolve,reject)=>{
    child=spawn(process.env.DBTERM_SSH_ACCEPTANCE_BINARY||join(process.cwd(),'src-tauri/target/debug/examples/ssh_memory_acceptance'),[],{env:{...process.env,DBTERM_SSH_FIXTURE_URL:'http://127.0.0.1:'+server.httpServer.address().port+(extendedLifecycle?'/?lifecycle=long':'')},stdio:['ignore','pipe','pipe']});
    let pending='';
    child.stdout.on('data',data=>process.stdout.write(data));
    child.stderr.on('data',data=>{
      pending+=data; const lines=pending.split('\n'); pending=lines.pop();
      for(const line of lines) {
        if(line.startsWith('probe: {')) {
          const rows=processes();
          for(const row of rows) if(!before.has(row.pid) && (row.command.includes('WebKit') || row.pid===child.pid)) owned.add(row.pid);
          const report=JSON.parse(line.slice(7));
          report.processSnapshot=rows.filter(row=>owned.has(row.pid));
          report.totalRssMiB=report.processSnapshot.reduce((sum,row)=>sum+row.rssKiB,0)/1024;
          console.log(JSON.stringify(report));
        } else process.stderr.write(line+'\n');
      }
    });
    const timeout=setTimeout(()=>{child.kill('SIGTERM');reject(Error('SSH memory acceptance timeout'));},extendedLifecycle?720000:360000);
    child.on('error',error=>{clearTimeout(timeout);reject(error);});
    child.on('exit',code=>{clearTimeout(timeout);resolve(code);});
  });
  if(code!==0) throw Error('SSH memory acceptance exit '+code);
} finally {
  if(child && child.exitCode===null && !child.killed) child.kill('SIGTERM');
  if(server) await new Promise(resolve=>server.httpServer.close(resolve));
  await rm(dir,{recursive:true,force:true});
}
