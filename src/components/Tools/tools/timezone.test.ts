import test from 'node:test'
import assert from 'node:assert/strict'
import { parseZonedTime, parseTimestamp, formatZonedTime, zoneOffsetLabel } from './timezone.ts'

test('Beijing, UTC and cross-day timezone conversion preserve the instant', () => {
  const [ms] = parseZonedTime('2026-11-29 10:20:21.928', 'Asia/Shanghai')
  assert.equal(new Date(ms).toISOString(), '2026-11-29T02:20:21.928Z')
  assert.equal(formatZonedTime(ms, 'America/Los_Angeles', 'millisecond'), '2026-11-28 18:20:21.928')
  assert.deepEqual(parseZonedTime('2026-11-29 02:20:21.928', 'UTC'), [ms])
  assert.equal(zoneOffsetLabel(ms, 'Asia/Kolkata'), 'UTC+05:30')
  assert.equal(zoneOffsetLabel(ms, 'America/New_York'), 'UTC−05:00')
})
test('precision only changes display, timestamps explicitly select units', () => {
  assert.equal(parseTimestamp('1795918821.928', 'seconds'), 1795918821928)
  assert.equal(parseTimestamp('1795918821928', 'milliseconds'), 1795918821928)
  assert.equal(parseTimestamp('0', 'seconds'), 0)
  assert.equal(parseTimestamp('1.001', 'seconds'), 1001)
  assert.equal(parseTimestamp('-1.001', 'seconds'), -1001)
  assert.equal(parseTimestamp('1.9999', 'seconds'), 1999)
  assert.equal(parseTimestamp('1001.9', 'milliseconds'), 1001)
  assert.equal(parseTimestamp('-1', 'milliseconds'), -1)
  assert.equal(formatZonedTime(-1, 'UTC', 'millisecond'), '1969-12-31 23:59:59.999')
  assert.equal(formatZonedTime(1795918821928, 'UTC', 'minute'), '2026-11-29 02:20')
  assert.equal(formatZonedTime(1795918821928, 'UTC', 'second'), '2026-11-29 02:20:21')
  assert.throws(() => parseTimestamp('', 'seconds'))
  assert.throws(() => parseTimestamp('99999999999999999', 'milliseconds'))
})
test('calendar validation and DST gaps or repeated times are explicit', () => {
  assert.throws(() => parseZonedTime('2026-02-30 12:00', 'UTC'))
  assert.throws(() => parseZonedTime('2026-11-29 24:00', 'UTC'))
  assert.throws(() => parseZonedTime('2026-03-08 02:30', 'America/New_York'), /不存在/)
  const repeated = parseZonedTime('2026-11-01 01:30', 'America/New_York')
  assert.equal(repeated.length, 2)
  assert.equal(repeated[1] - repeated[0], 3600000)
  assert.equal(zoneOffsetLabel(parseZonedTime('2026-07-01 12:00', 'America/New_York')[0], 'America/New_York'), 'UTC−04:00')
})
