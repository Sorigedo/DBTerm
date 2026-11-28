/** 只阻止浏览器回退到整页全选；功能区域仍由自己的快捷键处理。 */
export function attachScopedSelectAll() {
  const onKeyDown = (event: KeyboardEvent) => {
    if (!(event.metaKey || event.ctrlKey) || event.altKey || event.key.toLowerCase() !== 'a') return
    const target = event.target
    if (target instanceof HTMLElement && target.closest('input, textarea, [contenteditable="true"], .cm-editor, .xterm')) return
    event.preventDefault()
  }
  window.addEventListener('keydown', onKeyDown)
  return () => window.removeEventListener('keydown', onKeyDown)
}
