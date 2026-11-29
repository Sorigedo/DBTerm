import { ALargeSmall, Binary, Braces, Code2, FileDown, Fingerprint, GitCompare, Hash, KeyRound, Link, Palette, Regex, Shield, Shuffle, TextCursorInput, Timer, type LucideIcon } from 'lucide-react'
import type { ToolId } from '../../types'

export interface ToolInfo {
  id: ToolId
  title: string
  desc: string
  Icon: LucideIcon
}

export const TOOLS: ToolInfo[] = [
  { id: 'json', title: 'JSON 格式化', desc: '格式化、压缩与校验 JSON', Icon: Braces },
  { id: 'base64', title: 'Base64 编解码', desc: '文本编码与解码', Icon: Code2 },
  { id: 'url', title: 'URL 编解码', desc: '链接编解码与参数解析', Icon: Link },
  { id: 'timestamp', title: '时间戳转换', desc: '时间戳与多时区转换', Icon: Timer },
  { id: 'uuid', title: 'UUID 生成', desc: '批量生成 UUID v4', Icon: Fingerprint },
  { id: 'hash', title: 'Hash 计算', desc: '计算 SHA 系列摘要', Icon: Hash },
  { id: 'jwt', title: 'JWT 解析', desc: '查看令牌头部与载荷', Icon: KeyRound },
  { id: 'regex', title: '正则测试', desc: '匹配、分组与替换预览', Icon: Regex },
  { id: 'color', title: '颜色转换', desc: 'HEX / RGB / HSL 转换', Icon: Palette },
  { id: 'text', title: '文本统计', desc: '统计字数、行数与字节', Icon: TextCursorInput },
  { id: 'password', title: '随机密码', desc: '生成密码、令牌与 PIN', Icon: Shield },
  { id: 'case', title: '大小写转换', desc: '转换大小写与命名格式', Icon: ALargeSmall },
  { id: 'diff', title: '文本对比', desc: '左右对照文件与文本差异', Icon: GitCompare },
  { id: 'number', title: '进制转换', desc: '二、八、十、十六进制互转', Icon: Binary },
  { id: 'documentConvert', title: '文档转换', desc: '选择文件并转换格式', Icon: FileDown },
]

export function getToolInfo(id: ToolId): ToolInfo {
  return TOOLS.find(t => t.id === id) ?? TOOLS[0]
}

export interface ToolGroup {
  id: 'textTools' | 'encodingTools' | 'randomTools'
  title: string
  desc: string
  Icon: LucideIcon
  toolIds: ToolId[]
}

export const TOOL_GROUPS: ToolGroup[] = [
  { id: 'textTools', title: '文本工具', desc: '文本统计、大小写与差异对比', Icon: TextCursorInput, toolIds: ['text', 'case', 'diff'] },
  { id: 'encodingTools', title: '编码转换', desc: 'Base64 与 URL 编解码', Icon: Code2, toolIds: ['base64', 'url'] },
  { id: 'randomTools', title: '随机生成', desc: '生成 UUID、密码、令牌与 PIN', Icon: Shuffle, toolIds: ['uuid', 'password'] },
]

export type ToolEntry = { kind: 'tool'; tool: ToolInfo } | { kind: 'group'; group: ToolGroup }

// Groups take the position of their first tool; tool IDs and detail pages stay intact.
export const TOOL_ENTRIES: ToolEntry[] = TOOLS.flatMap((tool): ToolEntry[] => {
  const group = TOOL_GROUPS.find(item => item.toolIds.includes(tool.id))
  if (!group) return [{ kind: 'tool', tool }]
  return group.toolIds[0] === tool.id ? [{ kind: 'group', group }] : []
})
