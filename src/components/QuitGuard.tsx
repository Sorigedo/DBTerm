import { useEffect } from 'react'
import { useAppStore } from '../stores/appStore'
import { useConfirmStore } from '../stores/confirmStore'

// 由主窗口处理程序坞、Cmd+Q 和菜单退出，避免多窗口重复确认。
export default function QuitGuard() {
  useEffect(() => {
    let disposers: Array<() => void> = []
    let busy = false
    let confirming = false

    function bringToFront() {
      // 让确认框独立于窗口激活结果，唤起失败也不能放行退出。
      void import('@tauri-apps/api/core').then(({ invoke }) => invoke('show_quit_confirmation'))
        .catch(error => console.warn('无法将退出确认窗口切到前台', error))
    }

    // 有未保存内容 → 弹确认返回是否继续退出；无未保存 → 直接 true
    async function shouldQuit(): Promise<boolean> {
      const unsaved = useAppStore.getState().unsavedTabs()
      if (unsaved.length === 0) return true
      confirming = true
      bringToFront()
      return useConfirmStore.getState().ask({
        tone: 'danger',
        title: '退出确认',
        message: `有 ${unsaved.length} 项未保存的内容（查询 / 视图 / 函数 / 存储过程），退出将丢失这些更改。确定退出吗？`,
        detail: unsaved.map(t => `• ${t.title}`).join('\n'),
        confirmText: '仍要退出',
      })
    }
    async function tryQuit() {
      if (busy) {
        if (confirming) bringToFront()
        return
      }
      busy = true
      try {
        const ok = await shouldQuit()
        confirming = false
        if (ok) {
          const { invoke } = await import('@tauri-apps/api/core')
          await invoke('confirm_app_exit')
        }
      } finally {
        busy = false
      }
    }

    ;(async () => {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      if (getCurrentWindow().label !== 'main') return
      const { listen } = await import('@tauri-apps/api/event')
      // 程序坞 / Cmd+Q / 菜单退出
      const un1 = await listen('app:quit-requested', () => { void tryQuit() })
      disposers.push(un1)
    })()

    return () => { disposers.forEach(d => d()) }
  }, [])
  return null
}
