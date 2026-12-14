import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'

const source = readFileSync(new URL('./MigrationWizard.tsx', import.meta.url), 'utf8')

test('minimizing migration keeps the wizard mounted and exposes a restore control', () => {
  assert.match(source, /const \[minimized, setMinimized\] = useState\(false\)/)
  assert.match(source, /if \(minimized\) \{[\s\S]*?return createPortal\(/)
  assert.match(source, /aria-label=\{`\$\{taskLabel\}：\$\{taskName\}，已处理/)
  assert.match(source, /onClick=\{\(\) => setMinimized\(false\)\}/)
  assert.match(source, /aria-label="最小化迁移任务"/)
  assert.match(source, /onClick=\{\(\) => setMinimized\(true\)\}/)
  assert.match(source, /迁移期间可最小化任务并继续使用数据库界面/)
})
