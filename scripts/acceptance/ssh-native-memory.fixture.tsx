// Test-only entry. Never imports application startup or saved connections.
import React from 'react';
import { createRoot } from 'react-dom/client';
import Terminal from '/src/components/Terminal/index.tsx';
import { useAppStore } from '/src/stores/appStore.ts';
import { markDetaching, clearDetaching, markAdopt } from '/src/utils/adopt.ts';
import '/src/index.css';
const native = window.__TAURI_INTERNALS__.invoke;
const extendedLifecycle = new URLSearchParams(location.search).get('lifecycle') === 'long';
const terminalReferences = [];
const finalized = {terminal:new Set(),element:new Set(),buffer:new Set(),sentinel:new Set()};
const finalization = typeof FinalizationRegistry === 'function'
  ? new FinalizationRegistry(({kind,id})=>finalized[kind].add(id)) : null;
window.fixtureTrackTerminal = terminal => {
  const id=terminalReferences.length;
  const sentinel={id};
  terminalReferences.push({id,terminal:new WeakRef(terminal),element:new WeakRef(terminal.element),buffer:new WeakRef(terminal.buffer.active),sentinel:new WeakRef(sentinel)});
  for(const [kind,value] of [['terminal',terminal],['element',terminal.element],['buffer',terminal.buffer.active],['sentinel',sentinel]]) finalization?.register(value,{kind,id});
};
const activeEventListeners = new Map();
const eventCallbackIds = new Set();
const pendingInvokes = new Map();
const frontendStats = (observeWeak = true) => ({
  domNodes:document.getElementsByTagName('*').length,
  terminalNodes:document.querySelectorAll('.xterm').length,
  liveTerminals:observeWeak?terminalReferences.filter(ref=>ref.terminal.deref()).length:null,
  liveElements:observeWeak?terminalReferences.filter(ref=>ref.element.deref()).length:null,
  liveBuffers:observeWeak?terminalReferences.filter(ref=>ref.buffer.deref()).length:null,
  liveSentinels:observeWeak?terminalReferences.filter(ref=>ref.sentinel.deref()).length:null,
  finalized:Object.fromEntries(Object.entries(finalized).map(([kind,ids])=>[kind,ids.size])),
  finalizedIds:Object.fromEntries(Object.entries(finalized).map(([kind,ids])=>[kind,[...ids]])),
  finalizationSupported:Boolean(finalization),
  createdTerminals:terminalReferences.length,
  currentPendingBytes:window.fixtureTerminal?._core?._writeBuffer?._pendingData ?? null,
  retainedPendingBytes:observeWeak?terminalReferences.reduce((sum,ref)=>sum+(ref.terminal.deref()?._core?._writeBuffer?._pendingData??0),0):null,
  activeEventListeners:[...activeEventListeners.values()],
  retainedEventCallbackIds:[...eventCallbackIds].filter(id=>window.__TAURI_INTERNALS__.callbacks?.has(id)),
  tauriCallbackCount:window.__TAURI_INTERNALS__.callbacks?.size??null,
  pendingInvokes:Object.fromEntries([...pendingInvokes].filter(([,count])=>count>0)),
  weakObservation:observeWeak,
  heap:performance.memory?{used:performance.memory.usedJSHeapSize,total:performance.memory.totalJSHeapSize}:null,
});
let outputTail = '', blocks = 0;
window.fixtureReceive = bytes => {
  const text = outputTail + new TextDecoder().decode(bytes);
  const pattern = /BLOCK-(\d{5}) /g;
  let match;
  while ((match = pattern.exec(text))) {
    if (Number(match[1]) !== blocks % 4096) throw Error('missing or reordered SSH output block ' + blocks);
    blocks++;
  }
  outputTail = text.slice(-11);
};
window.fixtureInvoke = async (command, args = {}, options) => {
  pendingInvokes.set(command,(pendingInvokes.get(command)??0)+1);
  try {
    const result=await (command==='connect_ssh'
      ? native('fixture_connect',{sessionId:args.sessionId,runId:args.runId})
      : native(command,args,options));
    if(command==='plugin:event|listen'){activeEventListeners.set(result,{id:result,event:args.event,handler:args.handler});eventCallbackIds.add(args.handler);}
    if(command==='plugin:event|unlisten')activeEventListeners.delete(args.eventId);
    return result;
  } finally {pendingInvokes.set(command,(pendingInvokes.get(command)??1)-1);}
};
const tick = ms => new Promise(resolve => setTimeout(resolve, ms));
const report = async (stage, details = {}, observeWeak = true) => { await native('acceptance_progress', {message: JSON.stringify({stage, ...details, frontend:frontendStats(observeWeak), stats: await native('fixture_stats')})}); await tick(200); };
const fail = error => native('acceptance_result', {result: {ok: false, error: String(error)}});
window.addEventListener('error', event => fail(event.message));
window.addEventListener('unhandledrejection', event => fail(event.reason));
useAppStore.setState({connections: [{id: 'fixture-memory-only', name: 'memory-only', type: 'ssh', host: '127.0.0.1', useSsl: false, createdAt: 0, updatedAt: 0}]});
const wait = async (predicate, label) => {
  const deadline = Date.now() + 120000;
  while (!(await predicate())) {
    if (Date.now() > deadline) throw Error('timeout: ' + label);
    await tick(20);
  }
};
const tail = () => {
  const buffer = window.fixtureTerminal?.buffer.active;
  if (!buffer) return '';
  const lines = [];
  const end = buffer.baseY + buffer.cursorY + 1;
  for (let i = Math.max(0, end - 20); i < end; i++) lines.push(buffer.getLine(i)?.translateToString(true));
  return lines.join('\n');
};
let root;
let sessionId;
async function mount(index) {
  await native('acceptance_progress', {message:'mounting '+index+' root='+Boolean(document.getElementById('root'))});
  sessionId = 'fixture-ssh-' + index;
  root = createRoot(document.getElementById('root'));
  root.render(React.createElement(Terminal, {sessionId, connectionId: 'fixture-memory-only', connType: 'ssh', active: true}));
  setTimeout(() => native('acceptance_progress', {message:'mount state '+document.body.innerText.slice(0,200)+' terminal='+Boolean(window.fixtureTerminal)}),2000);
  await wait(() => tail().includes('fixture@loopback:~$'), 'SSH shell prompt');
}
async function adoptSession() {
  const retainedId = sessionId;
  markDetaching(retainedId);
  root.unmount(); root = null; window.fixtureTerminal = null;
  clearDetaching(retainedId);
  const before = await native('fixture_stats');
  if (before.sessions !== 1 || before.peers !== 1) throw Error('detach closed live SSH session');
  markAdopt(retainedId);
  root = createRoot(document.getElementById('root'));
  root.render(React.createElement(Terminal, {sessionId: retainedId, connectionId: 'fixture-memory-only', connType: 'ssh', active: true}));
  await tick(1000);
  await echo('adopted-session');
  const after = await native('fixture_stats');
  if (after.sessions !== 1 || after.peers !== 1) throw Error('adopt opened another SSH session');
  await report('adopted');
}
const send = command => native('write_to_ssh', {id: sessionId, data: Array.from(new TextEncoder().encode(command + '\r'))});
async function echo(command) {
  await send(command);
  await wait(() => tail().includes('REPLY:' + command), 'echo response');
}
async function close() {
  root.unmount(); root = null; window.fixtureTerminal = null;
  await wait(async () => {const stats = await native('fixture_stats'); return stats.sessions === 0 && stats.peers === 0;}, 'SSH connection cleanup');
}
(async () => {
  await mount(0);
  await report('baseline');
  for (let round = 0; round < 3; round++) {
    for (let i = 0; i < 100; i++) await echo('echo-' + round + '-' + i);
    await report('echoes', {round, count: 100});
    await send('stream');
    for (let sample = 0; sample < 5; sample++) {
      await tick(5000);
      if (round === 0 && sample === 1) {const until = performance.now() + 1500; while (performance.now() < until) { /* slow consumer */ }}
      await report('streaming', {round, sample});
    }
    await wait(() => tail().includes('STREAM-DONE'), 'stream completion');
    if (blocks !== (round + 1) * 4096) throw Error('incomplete stream block count ' + blocks);
    await echo('after-stream-' + round);
    await report('stream-complete', {round});
  }
  await adoptSession();
  await close(); await report('closed');
  for (let cycle = 1; cycle <= 8; cycle++) {
    await mount(cycle); await echo('reopen-' + cycle); await close();
    await report('reopened-closed', {cycle});
  }
  await tick(5000); await report('settling', {elapsedMs:5000});
  await tick(10000); await report('settled', {elapsedMs:15000});
  await tick(15000); await report('settled-30s', {elapsedMs:30000});
  if(extendedLifecycle){
    // Same-process repeated normal work, with no forced GC or artificial heap pressure.
    // Batch reports intentionally do not dereference WeakRefs during quiet periods.
    for(let batch=1;batch<=3;batch++){
      for(let cycle=1;cycle<=8;cycle++){
        await mount(8+8*(batch-1)+cycle);await echo('long-reopen-'+batch+'-'+cycle);await close();
      }
      await report('lifecycle-batch-closed',{batch,cycles:8},false);
      await tick(15000);await report('lifecycle-batch-quiet',{batch,elapsedMs:15000},false);
    }
    let previous=0;
    for(const elapsedMs of [5000,15000,30000,60000,120000]){
      await tick(elapsedMs-previous);previous=elapsedMs;
      await report('lifecycle-natural-settle',{elapsedMs},false);
    }
    await report('lifecycle-final-weak-observation',{elapsedMs:120000});
  }
  await native('acceptance_result', {result: {ok: true, echoes: extendedLifecycle?336:312, adoptedSessions: 1, streamRounds: 3, verifiedBlocks: blocks, lifecycleMode:extendedLifecycle?'long':'standard', stats: await native('fixture_stats')}});
})().catch(fail);
