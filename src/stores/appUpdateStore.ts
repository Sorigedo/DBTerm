import { create } from 'zustand'
import { getVersion } from '@tauri-apps/api/app'
import { invoke } from '@tauri-apps/api/core'
import appPackage from '../../package.json'
import { isNewerRelease } from '../utils/appUpdateVersion'
import { shouldPromptUpdate, type UpdatePreference } from '../utils/appUpdatePrompt'
import { toast } from './toastStore'

const LATEST_RELEASE_URL = 'https://github.com/Sorigedo/DBTerm/releases/latest'

interface ReleaseInfo { currentVersion: string; latestVersion: string; releaseUrl: string }
interface UpdateState {
  promptOpen: boolean
  currentVersion: string
  release: ReleaseInfo | null
  checking: boolean
  checked: boolean
  manualCheck: boolean
  error: string
}

export const useAppUpdateStore = create<UpdateState>(() => ({
  promptOpen: false,
  currentVersion: appPackage.version,
  release: null,
  checking: false,
  checked: false,
  manualCheck: false,
  error: '',
}))

const PREFERENCE_KEY = 'dbterm-update-preference'
let dismissedVersion = ''
function updatePreference(): UpdatePreference {
  try {
    const value = JSON.parse(localStorage.getItem(PREFERENCE_KEY) || '{}')
    return { skippedVersion: typeof value?.skippedVersion === 'string' ? value.skippedVersion : undefined, remindAfter: typeof value?.remindAfter === 'number' ? value.remindAfter : undefined }
  } catch { return {} }
}
export function dismissUpdatePrompt(action: 'later' | 'skip' | 'opened' = 'later') {
  const release = useAppUpdateStore.getState().release
  if (release) {
    dismissedVersion = release.latestVersion
    const preference = updatePreference()
    if (action === 'skip') preference.skippedVersion = release.latestVersion
    if (action === 'later' || action === 'opened') preference.remindAfter = Date.now() + 24 * 60 * 60 * 1000
    try { localStorage.setItem(PREFERENCE_KEY, JSON.stringify(preference)) } catch { /* 当前窗口仍不重复提示 */ }
  }
  useAppUpdateStore.setState({ promptOpen: false })
}

let versionRequest: Promise<void> | undefined
export function loadAppVersion(): Promise<void> {
  if (!('__TAURI_INTERNALS__' in window)) return Promise.resolve()
  return versionRequest ??= getVersion().then(currentVersion => {
    useAppUpdateStore.setState({ currentVersion })
  }).catch(() => { versionRequest = undefined })
}

export async function openAppRelease() {
  try {
    await invoke('open_url', { url: LATEST_RELEASE_URL })
    return true
  } catch (error) {
    toast.error('无法打开下载页面：' + String(error), { transient: true })
    return false
  }
}

export async function shareAppRelease() {
  try {
    const text = 'DBTerm：SSH 终端与数据库客户端\n' + LATEST_RELEASE_URL
    if ('__TAURI_INTERNALS__' in window) {
      const { writeText } = await import('@tauri-apps/plugin-clipboard-manager')
      await writeText(text)
    } else {
      await navigator.clipboard.writeText(text)
    }
    toast.success('分享链接已复制')
  } catch (error) {
    toast.error('复制分享链接失败：' + String(error), { transient: true })
  }
}

let pending: Promise<void> | undefined
export function checkAppUpdate(manual = false): Promise<void> {
  if (pending) {
    if (manual) useAppUpdateStore.setState({ manualCheck: true })
    return pending
  }
  if (!('__TAURI_INTERNALS__' in window)) {
    useAppUpdateStore.setState({ error: '请在桌面应用内检查更新', manualCheck: manual })
    return Promise.resolve()
  }
  useAppUpdateStore.setState({ checking: true, error: '', manualCheck: manual })
  pending = (async () => {
    try {
      const info = await invoke<ReleaseInfo | null>('check_app_update')
      const currentVersion = info?.currentVersion ?? useAppUpdateStore.getState().currentVersion
      const release = info && isNewerRelease(info.latestVersion, currentVersion) ? info : null
      const manual = useAppUpdateStore.getState().manualCheck
      const promptOpen = !!release && (manual || (dismissedVersion !== release.latestVersion && shouldPromptUpdate(release.latestVersion, currentVersion, updatePreference(), Date.now())))
      useAppUpdateStore.setState({ currentVersion, release, checked: true, error: '', promptOpen })
    } catch (error) {
      useAppUpdateStore.setState({ error: '检查更新失败，请稍后重试：' + String(error) })
    } finally {
      pending = undefined
      useAppUpdateStore.setState({ checking: false })
    }
  })()
  return pending
}

/** 启动及重新激活窗口时检测；同一窗口六小时内不重复请求。 */
export function attachAppUpdateCheck() {
  if (!('__TAURI_INTERNALS__' in window)) return () => {}
  let lastCheck = 0
  let disposed = false
  const check = async () => {
    if (disposed || document.visibilityState === 'hidden' || Date.now() - lastCheck < 6 * 60 * 60 * 1000) return
    lastCheck = Date.now()
    await checkAppUpdate()
  }
  void loadAppVersion()
  const timer = window.setTimeout(() => { void check() }, 5000)
  window.addEventListener('focus', check)
  return () => {
    disposed = true
    window.clearTimeout(timer)
    window.removeEventListener('focus', check)
  }
}
