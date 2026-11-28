import assert from 'node:assert/strict'
import test from 'node:test'
import { parseTabbyProfiles } from './tabbyImport.ts'

test('Tabby SSH config imports only safe fields and maps a profile group', () => {
  const profiles = parseTabbyProfiles(`
profiles:
  ssh:
    - id: ssh-1
      type: ssh
      name: staging
      group: group-1
      options:
        host: db.example.test
        port: 2222
        user: deploy
        auth: publicKey
        privateKeys:
          - /Users/me/.ssh/id_ed25519
        password: secret-reference
        proxyCommand: dangerous-command
        scripts:
          - command: do-not-run
profileGroups:
  - id: group-1
    name: Staging
    parentGroupId: root
`)
  assert.deepEqual(profiles, [{
    id: 'tabby-ssh-1-0', name: 'staging', host: 'db.example.test', port: 2222,
    username: 'deploy', keyPath: '/Users/me/.ssh/id_ed25519', groupName: 'Staging',
  }])
})

test('Tabby importer skips profiles with invalid hosts or ports', () => {
  const profiles = parseTabbyProfiles(`profiles:\n  ssh:\n    - name: bad-host\n      options:\n        port: 22\n    - name: bad-port\n      options:\n        host: example.test\n        port: 70000\n`)
  assert.deepEqual(profiles, [])
})

test('Tabby importer rejects YAML aliases instead of guessing their meaning', () => {
  assert.throws(() => parseTabbyProfiles('profiles: &p\n  ssh: []\ncopy: *p\n'), /Tabby YAML 包含不支持的别名或对象结构/)
})
