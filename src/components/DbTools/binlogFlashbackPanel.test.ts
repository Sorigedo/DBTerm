import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'

const source = readFileSync(new URL('./BinlogFlashbackPanel.tsx', import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const builderStart = source.indexOf('  const genFlashbackCmd = () => {')
const builderEnd = source.indexOf('\n\n  const copyCmd', builderStart)
const builder = source.slice(builderStart, builderEnd)

test('binlog source extraction finds the command block in Windows CRLF checkouts', () => {
  const windowsSource = source.replaceAll('\n', '\r\n').replace(/\r\n/g, '\n')
  const start = windowsSource.indexOf('  const genFlashbackCmd = () => {')
  const end = windowsSource.indexOf('\n\n  const copyCmd', start)
  assert.ok(start >= 0)
  assert.ok(end > start)
})

test('MySQL and MariaDB retain one shared binlog flashback command template', () => {
  assert.ok(source.includes("const supported = connType === 'mysql' || connType === 'mariadb'"))
  assert.equal((builder.match(/mysqlbinlog --flashback/g) ?? []).length, 1)
  const template = builder.match(/return `([\s\S]*?)`/)?.[1]
  assert.ok(template)
  const rendered = template
    .replaceAll('${from}', ' --start-position=123')
    .replaceAll('${until}', ' --stop-position=456')
    .replaceAll('${filterTbl}', ' --table=orders')
    .replaceAll('${selectedLog}', 'mysql-bin.000001')
    .replaceAll('\\'.repeat(3) + 'n', '\\' + '\n')
  assert.equal(rendered, [
    'mysqlbinlog --flashback --start-position=123 --stop-position=456 --table=orders \\',
    '  --host=<HOST> --port=<PORT> -u <USER> -p \\',
    '  mysql-bin.000001 | mysql -h <TARGET> -u <USER> -p',
  ].join('\n'))
})
