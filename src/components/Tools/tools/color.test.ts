import test from 'node:test'
import assert from 'node:assert/strict'
import { parseColor } from './color.ts'
test('color parsing preserves existing formats with complete syntax', () => {
  assert.deepEqual(parseColor('#abc'), [170, 187, 204, 1])
  assert.deepEqual(parseColor('rgb(1, 2, 3)'), [1, 2, 3, 1])
  assert.equal(parseColor('rgb(1,2,3)junk'), null)
})
test('color parsing preserves alpha and supports HSL input', () => {
  assert.deepEqual(parseColor('rgba(1,2,3,0.25)'), [1, 2, 3, 0.25])
  assert.deepEqual(parseColor('hsl(120,100%,50%)'), [0, 255, 0, 1])
  assert.deepEqual(parseColor('hsla(-120,100%,50%,0.5)'), [0, 0, 255, 0.5])
  assert.deepEqual(parseColor('#0000'), [0, 0, 0, 0])
  assert.deepEqual(parseColor('#11223380'), [17, 34, 51, 128 / 255])
  assert.equal(parseColor('rgba(1,2,3,.)'), null)
})
