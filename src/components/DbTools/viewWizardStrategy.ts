import type { ConnType } from '../../types'

type FormatterDialect = 'mysql' | 'postgresql' | 'sqlite' | 'tsql' | 'plsql'

function viewWizardQid(connType: ConnType, ident: string): string {
  if (connType === 'sqlServer') return '[' + ident.replace(/]/g, ']]') + ']'
  if (['postgres', 'kingBase', 'openGauss', 'sqlite', 'duckdb', 'oracle'].includes(connType)) {
    return '"' + ident.replace(/"/g, '""') + '"'
  }
  return '`' + ident.replace(/`/g, '``') + '`'
}

function dialectFor(connType: ConnType): FormatterDialect {
  switch (connType) {
    case 'postgres': case 'kingBase': case 'openGauss': case 'duckdb': return 'postgresql'
    case 'sqlite': return 'sqlite'
    case 'sqlServer': return 'tsql'
    case 'oracle': return 'plsql'
    case 'mysql': case 'mariadb': case 'tidb': case 'oceanBase': case 'clickHouse':
    case 'redis': case 'mongodb': case 'local': case 'ssh': return 'mysql'
    default: {
      const unreachable: never = connType
      return unreachable
    }
  }
}

async function formatSelect(connType: ConnType): Promise<string> {
  try {
    const { format } = await import('sql-formatter')
    return format('SELECT *\nFROM table_name', { language: dialectFor(connType), tabWidth: 2, keywordCase: 'upper' })
  } catch {
    return 'SELECT *\nFROM table_name'
  }
}

export async function buildViewWizardDdl(connType: ConnType, name: string): Promise<string> {
  const formatted = await formatSelect(connType)
  return `CREATE OR REPLACE VIEW ${viewWizardQid(connType, name)} AS\n${formatted}`
}
