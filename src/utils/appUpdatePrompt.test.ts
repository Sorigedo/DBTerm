import test from 'node:test'
import assert from 'node:assert/strict'
import { shouldPromptUpdate } from './appUpdatePrompt.ts'

test('update prompt respects only exact skipped version and installed version', () => {
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', {}), true)
  assert.equal(shouldPromptUpdate('v0.2.2', '0.2.1', { skippedVersion: '0.2.2' }), false)
  assert.equal(shouldPromptUpdate('v0.2.3', '0.2.1', { skippedVersion: 'v0.2.2' }), true)
  assert.equal(shouldPromptUpdate('v0.2.1', '0.2.1', {}), false)
  assert.equal(shouldPromptUpdate('v0.1.27', '0.2.1', {}), false)
})

test('legacy remindAfter must not suppress the next application launch', () => {
  const legacyPreference = { remindAfter: Date.now() + 24 * 60 * 60 * 1000 }
  assert.equal(shouldPromptUpdate('v0.2.3', '0.2.2', { ...legacyPreference, skippedVersion: undefined }), true)
})
