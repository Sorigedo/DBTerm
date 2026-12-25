import { getCurrentWindow } from '@tauri-apps/api/window'
import { WIN_TAG } from '../../utils/windowTag'
import { openSftpFileManagerWindow } from '../../utils/multiWindow'

interface ReturnRequest {
  tabId: string
  connId: string
  remotePath: string
  localPath: string
  single: boolean
  request: string
}

// 原面板在弹出后卸载，接收端与原窗口同寿命。
let receiver: BroadcastChannel | undefined
export let pendingDock: ReturnRequest | undefined

export async function detachFiles(connId: string, remotePath: string, localPath?: string) {
  const { useAppStore } = await import('../../stores/appStore')
  const tabId = useAppStore.getState().activeTabId
  if (!tabId) throw new Error('找不到当前终端标签')
  if (!receiver) {
    const channel = receiver = new BroadcastChannel('sftp-dock-' + WIN_TAG)
    channel.onmessage = ({ data }: MessageEvent<ReturnRequest>) => {
      if (!data.tabId) return
      const state = useAppStore.getState()
      if (!state.tabs.some(t => t.id === data.tabId && t.connectionId === data.connId && t.type === 'terminal')) {
        channel.postMessage({ request: data.request, error: '原终端标签已关闭，无法收回' })
        return
      }
      if (pendingDock || state.activeSshPanel === 'files') {
        channel.postMessage({ request: data.request, error: '请先关闭主窗口中已打开的文件面板' })
        return
      }
      pendingDock = data
      setTimeout(() => { if (pendingDock === data) pendingDock = undefined }, 4000)
      state.setActiveTab(data.tabId)
      useAppStore.setState({ activeSshPanel: 'files' })
      getCurrentWindow().setFocus().catch(() => {})
    }
  }
  await openSftpFileManagerWindow(connId, remotePath, { origin: WIN_TAG, tabId, localPath: localPath ?? '', single: localPath === undefined ? '1' : '0' })
}

export function confirmDock(data: ReturnRequest) {
  if (data !== pendingDock) return
  pendingDock = undefined
  receiver?.postMessage({ request: data.request })
}

export const originParams = new URLSearchParams(window.location.search)

export async function dockFiles(connId: string, remotePath: string, localPath: string) {
  const channel = new BroadcastChannel('sftp-dock-' + originParams.get('origin'))
  const request = WIN_TAG + Date.now()
  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('原窗口未响应，已保留当前窗口')), 4000)
      channel.onmessage = ({ data }) => {
        if (data.request !== request || data.tabId) return
        clearTimeout(timer)
        if (data.error) reject(new Error(data.error))
        else resolve()
      }
      channel.postMessage({ request, connId, remotePath, localPath, tabId: originParams.get('tabId'), single: originParams.get('single') === '1' })
    })
    await getCurrentWindow().close()
  } finally {
    channel.close()
  }
}
