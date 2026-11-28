import { useEffect, useRef, useState } from 'react'

/** Cached editor callbacks may retain their entire render scope. Keep the heavy
 * snapshot in this hook's scope and expose only a current-value container. */
export function useResultState<T>(initial: T) {
  const [value, setValue] = useState(initial)
  const current = useRef(value)
  current.current = value
  return [current, setValue] as const
}

/** Batch status changes mutate one row at a time; keeping the same array avoids
 * cloning every statement result for each completed query. The revision state
 * still schedules React rendering on every update. */
export function useMutableResultState<T>(initial: T) {
  const current = useRef(initial)
  const [revision, setRevision] = useState(0)
  const pendingFrame = useRef<number | null>(null)
  const disposed = useRef(false)
  const flush = () => {
    if (pendingFrame.current !== null) {
      cancelAnimationFrame(pendingFrame.current)
      pendingFrame.current = null
    }
    if (!disposed.current) setRevision(revision => revision + 1)
  }
  useEffect(() => {
    disposed.current = false
    return () => {
      disposed.current = true
      if (pendingFrame.current !== null) cancelAnimationFrame(pendingFrame.current)
      pendingFrame.current = null
    }
  }, [])
  const set = (next: T | ((previous: T) => T)) => {
    current.current = typeof next === 'function'
      ? (next as (previous: T) => T)(current.current)
      : next
    // Keep every completed statement immediately, but paint at most once per
    // frame. IPC can resolve thousands of times faster than the UI can paint.
    if (!disposed.current && pendingFrame.current === null) {
      pendingFrame.current = requestAnimationFrame(() => {
        pendingFrame.current = null
        if (!disposed.current) setRevision(revision => revision + 1)
      })
    }
  }
  // Consumers that memoize a derived view need this revision: the container
  // intentionally keeps its identity when one batch row changes.
  return [current, set, revision, flush] as const
}

/** Derived result lists must not become strong bindings in the editor scope. */
export function useCurrentResultView<T>(value: T) {
  const current = useRef(value)
  current.current = value
  return current
}
