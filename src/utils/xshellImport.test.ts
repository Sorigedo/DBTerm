import assert from 'node:assert/strict'
import test from 'node:test'
import { parseXshellFile } from './xshellImport.ts'

test('Xshell imports only SSH profiles and maps key auth without reading passwords', () => {
  const source = `[CONNECTION]\nProtocol=SSH\nHost=example.test\nPort=2222\n[AUTHENTICATION]\nUserName=alice\nMethod=PublicKey\nUserKey=/keys/alice`
  const rows = parseXshellFile('servers/prod.xsh', new TextEncoder().encode(source))
  assert.equal(rows.length, 1)
  assert.deepEqual(rows[0], {
    id: 'xshell-servers/prod.xsh-example.test-2222', name: 'prod', host: 'example.test', port: 2222,
    username: 'alice', keyPath: '/keys/alice', groupName: undefined,
  })
  const rejected = parseXshellFile('ftp.xsh', new TextEncoder().encode(source.replace('Protocol=SSH', 'Protocol=FTP')))
  assert.deepEqual(rejected, [])
})

test('Xshell rejects malformed ports and oversized files', () => {
  const source = `[CONNECTION]\nProtocol=SSH2\nHost=example.test\nPort=70000\n[AUTHENTICATION]\nUserName=alice`
  assert.deepEqual(parseXshellFile('bad.xsh', new TextEncoder().encode(source)), [])
  assert.throws(() => parseXshellFile('large.xsh', new Uint8Array(25 * 1024 * 1024 + 1)), /25 MiB/)
})
