// Test-only entry. Never imports application startup or saved connections.
import React from 'react';
import { createRoot } from 'react-dom/client';
import Terminal from '/src/components/Terminal/index.tsx';
import { useAppStore } from '/src/stores/appStore.ts';
import { markDetaching, clearDetaching, markAdopt } from '/src/utils/adopt.ts';
import '/src/index.css';
const native = window.__TAURI_INTERNALS__.invoke;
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
window.fixtureInvoke = (command, args = {}, options) => command === 'connect_ssh'
  ? native('fixture_connect', { sessionId: args.sessionId, runId: args.runId })
  : native(command, args, options);
const tick = ms => new Promise(resolve => setTimeout(resolve, ms));
const report = async (stage, details = {}) => { await native('acceptance_progress', {message: JSON.stringify({stage, ...details, stats: await native('fixture_stats')})}); await tick(200); };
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
  await tick(15000); await report('settled');
  await native('acceptance_result', {result: {ok: true, echoes: 312, adoptedSessions: 1, streamRounds: 3, verifiedBlocks: blocks, stats: await native('fixture_stats')}});
})().catch(fail);
