/** Keep bytes intact: UTF-8 characters and file-transfer packets may span events. */
export function decodeSshOutput(data: string | number[]): Uint8Array {
  if (typeof data !== 'string') return new Uint8Array(data)
  const fromBase64 = (Uint8Array as typeof Uint8Array & { fromBase64?: (value: string) => Uint8Array }).fromBase64
  if (fromBase64) return fromBase64(data)
  const binary = atob(data)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

/** Scan bytes directly; keep only a partial ASCII marker across events. */
export function createTransferMarkerDetector() {
  const marker = new TextEncoder().encode('TRZSZ:TRANSFER:')
  const prefix = new Uint8Array(marker.length)
  for (let i = 1, previous = 0; i < marker.length; i++) {
    while (previous > 0 && marker[i] !== marker[previous]) previous = prefix[previous - 1]
    if (marker[i] === marker[previous]) previous++
    prefix[i] = previous
  }
  let matched = 0
  return (bytes: Uint8Array): boolean => {
    for (let i = 0; i < bytes.length; i++) {
      while (matched > 0 && bytes[i] !== marker[matched]) matched = prefix[matched - 1]
      if (bytes[i] === marker[matched]) matched++
      if (matched === marker.length) { matched = 0; return true }
    }
    return false
  }
}
