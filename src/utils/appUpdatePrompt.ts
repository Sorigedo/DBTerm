import { isNewerRelease } from './appUpdateVersion.ts'

export interface UpdatePreference { skippedVersion?: string; remindAfter?: number }
export function shouldPromptUpdate(latest: string, current: string, preference: UpdatePreference, now: number): boolean {
  return isNewerRelease(latest, current)
    && latest.replace(/^v/, '') !== preference.skippedVersion?.replace(/^v/, '')
    && !(Number.isFinite(preference.remindAfter) && preference.remindAfter! > now)
}
