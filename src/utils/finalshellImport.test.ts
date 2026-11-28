import assert from 'node:assert/strict'
import test from 'node:test'
import { parseFinalShellFiles } from './finalshellImport.ts'

function file(name: string, value: unknown): File {
  return new File([JSON.stringify(value)], name, { type: 'application/json' })
}

test('FinalShell imports only recognized SSH records and maps folder metadata', async () => {
  const files = [
    file('root/conn/ssh_connect_config.json', {
      id: 'ssh1', name: 'prod', host: 'db.example', port: 2202, user_name: 'alice',
      conection_type: 100, authentication_type: 2, secret_key_id: 'key1', parent_id: 'folder1', password: 'must-not-import',
    }),
    file('root/conn/ftp_connect_config.json', { host: 'ftp.example', port: 21, conection_type: 1 }),
    file('root/folder.json', { id: 'folder1', name: 'Servers', parent_id: 'root', delete_time: 0 }),
  ]
  const result = await parseFinalShellFiles(files)
  assert.equal(result.profiles.length, 1)
  assert.deepEqual(result.profiles[0], {
    id: 'finalshell-ssh1-0', name: 'prod', host: 'db.example', port: 2202, username: 'alice',
    groupName: 'Servers', auth: 'key', warning: undefined,
  })
  assert.equal(result.skipped, 1)
})

test('FinalShell skips unrecognized protocols and rejects oversized selections', async () => {
  const unknownType = file('root/conn/unknown_connect_config.json', { host: 'example', port: 22 })
  const result = await parseFinalShellFiles([unknownType])
  assert.deepEqual(result, { profiles: [], skipped: 1 })
  const huge = new File([new Uint8Array(50 * 1024 * 1024 + 1)], 'huge.bin')
  await assert.rejects(() => parseFinalShellFiles([huge]), /50 MiB/)
})
