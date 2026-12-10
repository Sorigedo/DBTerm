import { create } from 'zustand'
import { getVersion } from '@tauri-apps/api/app'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import appPackage from '../../package.json'
import { isNewerRelease } from '../utils/appUpdateVersion'
import { shouldPromptUpdate, type UpdatePreference } from '../utils/appUpdatePrompt'
import { toast } from './toastStore'

const LATEST_RELEASE_URL = 'https://github.com/Sorigedo/DBTerm/releases/latest'

interface ReleaseInfo { currentVersion: string; latestVersion: string; releaseUrl: string; downloadAvailable?: boolean; assetName?: string; releaseNotes?: string[] }
interface DownloadProgress { version: string; downloaded: number; total: number | null }
interface DownloadedUpdate { version: string; assetName: string; size: number }
interface UpdateDownload extends DownloadProgress { status: 'downloading' | 'ready' | 'installing' | 'error'; error: string; assetName?: string }
interface UpdateState {
  promptOpen: boolean
  currentVersion: string
  release: ReleaseInfo | null
  checking: boolean
  checked: boolean
  manualCheck: boolean
  error: string
  download: UpdateDownload | null
}

export const useAppUpdateStore = create<UpdateState>(() => ({
  promptOpen: false,
  currentVersion: appPackage.version,
  release: null,
  checking: false,
  checked: false,
  manualCheck: false,
  error: '',
  download: null,
}))

const PREFERENCE_KEY = 'dbterm-update-preference'
let dismissedVersion = ''
function updatePreference(): UpdatePreference {
  try {
    const value = JSON.parse(localStorage.getItem(PREFERENCE_KEY) || '{}')
    return { skippedVersion: typeof value?.skippedVersion === 'string' ? value.skippedVersion : undefined }
  } catch { return {} }
}
export function dismissUpdatePrompt(action: 'later' | 'skip' | 'opened' = 'later') {
  const release = useAppUpdateStore.getState().release
  if (release) {
    dismissedVersion = release.latestVersion
    const preference = updatePreference()
    if (action === 'skip') preference.skippedVersion = release.latestVersion
    // 稍后提醒只影响本次运行；清除旧版本留下的 24 小时延迟字段。
    try { localStorage.setItem(PREFERENCE_KEY, JSON.stringify(preference)) } catch { /* 当前窗口仍不重复提示 */ }
  }
  useAppUpdateStore.setState({ promptOpen: false })
}

let downloadRequest: Promise<void> | undefined
export function downloadAppUpdate(): Promise<void> {
  if (downloadRequest) return downloadRequest
  const release = useAppUpdateStore.getState().release
  if (!release) return Promise.resolve()
  const version = release.latestVersion
  useAppUpdateStore.setState({ download: { version, downloaded: 0, total: null, status: 'downloading', error: '' } })
  downloadRequest = (async () => {
    let unlisten: (() => void) | undefined
    try {
      unlisten = await listen<DownloadProgress>('app:update-download-progress', ({ payload }) => {
        const download = useAppUpdateStore.getState().download
        if (download?.version !== payload.version || download.status !== 'downloading') return
        useAppUpdateStore.setState({ download: { ...download, downloaded: payload.downloaded, total: payload.total } })
      })
      const result = await invoke<DownloadedUpdate>('download_app_update', { version })
      useAppUpdateStore.setState({ promptOpen: true, download: { version: result.version, downloaded: result.size, total: result.size, assetName: result.assetName, status: 'ready', error: '' } })
    } catch (error) {
      const download = useAppUpdateStore.getState().download
      useAppUpdateStore.setState({ promptOpen: true, download: { version, downloaded: download?.downloaded ?? 0, total: download?.total ?? null, status: 'error', error: '下载失败：' + String(error) } })
    } finally {
      unlisten?.()
      downloadRequest = undefined
    }
  })()
  return downloadRequest
}

/** 调用前由界面确认未保存内容；原生准备安装程序成功后才退出应用。 */
export async function installAppUpdate() {
  const download = useAppUpdateStore.getState().download
  if (!download || download.status !== 'ready') return
  useAppUpdateStore.setState({ download: { ...download, status: 'installing', error: '' } })
  try {
    await invoke('install_app_update', { version: download.version })
  } catch (error) {
    useAppUpdateStore.setState({ download: { ...download, status: 'ready', error: '启动安装失败：' + String(error) } })
  }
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
      const state = useAppUpdateStore.getState()
      const activeDownload = state.download && ['downloading', 'ready', 'installing'].includes(state.download.status)
      const promptOpen = activeDownload ? (state.promptOpen || manual) : !!release && (manual || (dismissedVersion !== release.latestVersion && shouldPromptUpdate(release.latestVersion, currentVersion, updatePreference())))
      useAppUpdateStore.setState({ currentVersion, release: activeDownload ? state.release : release, checked: true, error: '', promptOpen })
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
  const check = async (startup = false) => {
    if (disposed || (!startup && document.visibilityState === 'hidden') || Date.now() - lastCheck < 6 * 60 * 60 * 1000) return
    lastCheck = Date.now()
    await checkAppUpdate()
    if (useAppUpdateStore.getState().error) lastCheck = 0
  }
  void loadAppVersion()
  void check(true)
  const onFocus = () => { void check() }
  window.addEventListener('focus', onFocus)
  return () => {
    disposed = true
    window.removeEventListener('focus', onFocus)
  }
}
