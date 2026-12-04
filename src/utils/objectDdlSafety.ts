/** Editing and saving must never silently rewrite security clauses or add DROP. */
export function preserveObjectDdl(raw: string): string { return raw }
export function objectSaveSql(edited: string): string { return edited }

/** 将已有对象的 CREATE 定义转换为当前引擎支持的替换形式。 */
export function objectEditSql(edited: string, connType: string, objType: 'view' | 'function' | 'procedure'): string {
  if (connType === 'sqlServer') {
    return edited.replace(/\bCREATE\s+(VIEW|FUNCTION|PROCEDURE)\b/i, 'ALTER $1')
  }
  if (objType === 'view' && ['mysql', 'mariadb', 'tidb', 'oceanBase'].includes(connType)) {
    return edited.replace(/^(\s*)CREATE\s+(?!OR\s+REPLACE\b)/i, '$1CREATE OR REPLACE ')
  }
  return edited
}
