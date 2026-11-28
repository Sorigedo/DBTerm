import { parseDocument } from 'yaml'

export interface TabbySshProfile {
  id: string
  name: string
  host: string
  port: number
  username: string
  keyPath: string
  groupName?: string
}

type YamlRecord = Record<string, unknown>

function record(value: unknown): YamlRecord | undefined {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as YamlRecord
    : undefined
}

function text(value: unknown): string {
  return typeof value === 'string' || typeof value === 'number' ? String(value).trim() : ''
}

export function parseTabbyProfiles(source: string): TabbySshProfile[] {
  if (source.length > 10 * 1024 * 1024) throw new Error('Tabby YAML 超过 10 MiB，已拒绝读取')
  const document = parseDocument(source, {
    strict: true,
    uniqueKeys: true,
    prettyErrors: false,
  })
  if (document.errors.length) throw new Error(`Tabby YAML 格式错误：${document.errors[0].message}`)
  let parsed: unknown
  try {
    parsed = document.toJS({ maxAliasCount: 0 })
  } catch {
    throw new Error('Tabby YAML 包含不支持的别名或对象结构')
  }
  const root = record(parsed)
  if (!root) throw new Error('Tabby 配置根节点必须是对象')
  const sshProfiles = record(root.profiles)?.ssh
  if (!Array.isArray(sshProfiles)) throw new Error('未找到 Tabby profiles.ssh 配置')
  if (sshProfiles.length > 10_000) throw new Error('Tabby SSH 会话超过 10,000 条，已拒绝导入')

  const groups = Array.isArray(root.profileGroups) ? root.profileGroups : []
  if (groups.length > 10_000) throw new Error('Tabby 分组超过 10,000 个，已拒绝导入')
  const groupData = new Map<string, { name: string; parent?: string }>()
  for (const value of groups) {
    const group = record(value)
    const id = text(group?.id), name = text(group?.name)
    if (id && name) groupData.set(id, { name, parent: text(group?.parentGroupId) || undefined })
  }
  const groupNames = new Map<string, string>()
  const groupNameFor = (id: string, visiting = new Set<string>()): string | undefined => {
    if (groupNames.has(id)) return groupNames.get(id)
    const group = groupData.get(id)
    if (!group || visiting.has(id) || visiting.size >= 64) return undefined
    visiting.add(id)
    const parentName = group.parent ? groupNameFor(group.parent, visiting) : undefined
    visiting.delete(id)
    const fullName = parentName ? `${parentName} / ${group.name}` : group.name
    groupNames.set(id, fullName)
    return fullName
  }
  for (const id of groupData.keys()) groupNameFor(id)

  const result: TabbySshProfile[] = []
  for (const [index, value] of sshProfiles.entries()) {
    const profile = record(value)
    const options = record(profile?.options)
    if (!profile || !options || profile.type !== 'ssh') continue
    const host = text(options.host)
    const name = text(profile.name) || host
    const port = options.port === undefined ? 22 : Number(options.port)
    if (!host || !name || !Number.isInteger(port) || port < 1 || port > 65535) continue
    const auth = text(options.auth).toLowerCase()
    const privateKeys = Array.isArray(options.privateKeys) ? options.privateKeys : []
    const keyPath = auth === 'publickey'
      ? privateKeys.map(text).find(Boolean) ?? ''
      : ''
    const groupId = text(profile.group)
    result.push({
      id: `tabby-${text(profile.id) || host}-${index}`,
      name,
      host,
      port,
      username: text(options.user),
      keyPath,
      groupName: groupNames.get(groupId),
    })
  }
  return result
}
