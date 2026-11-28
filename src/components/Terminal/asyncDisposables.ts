/** Own asynchronous listener registrations, including those resolving after cleanup. */
export function createAsyncDisposables() {
  const disposers = new Set<() => void>()
  let disposed = false
  const dispose = () => {
    if (disposed) return
    disposed = true
    for (const release of disposers) {
      try { release() } catch { /* continue releasing the other listeners */ }
    }
    disposers.clear()
  }
  return {
    dispose,
    isDisposed: () => disposed,
    async track(registration: Promise<() => void>): Promise<void> {
      try {
        const release = await registration
        if (disposed) release()
        else disposers.add(release)
      } catch (error) {
        dispose()
        throw error
      }
    },
  }
}
