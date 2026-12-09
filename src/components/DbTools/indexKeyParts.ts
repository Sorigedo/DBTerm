/** Split editable key expressions without treating quoted commas or nested calls as separators. */
export function parseIndexKeyParts(text: string, connType = 'mysql'): string[] {
  const postgres = ['postgres','kingBase','openGauss'].includes(connType)
  const mysql = ['mysql','mariadb','tidb','oceanBase'].includes(connType)
  const out: string[] = []
  let quote = '', depth = 0, start = 0
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (quote) {
      if (quote.startsWith('$')) {
        if (text.startsWith(quote,i)) {i += quote.length - 1;quote = ''}
      } else if (ch === quote) {
        if (text[i + 1] === quote) i++
        else quote = ''
      } else if (mysql && ch === '\\' && quote !== '`') i++
      continue
    }
    if (ch === "'" || ch === '"' || (mysql && ch === '`') || (connType === 'sqlServer' && ch === '[')) quote = ch === '[' ? ']' : ch
    else if (postgres && ch === '$') {
      const tag = text.slice(i).match(/^\$(?:[a-zA-Z_]\w*)?\$/)?.[0]
      if (tag) {quote = tag;i += tag.length - 1}
    } else if (ch === '(') depth++
    else if (ch === ')' && --depth < 0) throw new Error('索引键表达式括号不完整')
    else if (ch === ';' || text.startsWith('--',i) || text.startsWith('/*',i) || ch === '#') throw new Error('索引键只能包含字段或表达式，不能包含多条语句或注释')
    else if (ch === ',' && depth === 0) {out.push(text.slice(start,i).trim());start = i + 1}
  }
  if (quote || depth) throw new Error('索引键表达式引号或括号不完整')
  out.push(text.slice(start).trim())
  if (out.some(part => !part)) throw new Error('索引至少需要一个完整字段或表达式')
  return out
}
