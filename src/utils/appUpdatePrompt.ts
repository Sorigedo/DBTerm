import { isNewerRelease } from './appUpdateVersion.ts'

export interface UpdatePreference { skippedVersion?: string }
export function shouldPromptUpdate(latest: string, current: string, preference: UpdatePreference): boolean {
  return isNewerRelease(latest, current)
    && latest.replace(/^v/, '') !== preference.skippedVersion?.replace(/^v/, '')
}
