import { useLayoutEffect, useRef, useState, type InputHTMLAttributes } from 'react'
import { createPortal } from 'react-dom'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import type { TemporalKind } from './tableBrowserStrategy'
import './TableTemporalInput.css'

const pad = (n: number) => String(n).padStart(2, '0')
const dateText = (y: number, m: number, d: number) => [String(y).padStart(4, '0'), pad(m), pad(d)].join('-')
function nowParts() {
  const now = new Date()
  return { date: dateText(now.getFullYear(), now.getMonth()+1, now.getDate()),
    time: [now.getHours(), now.getMinutes(), now.getSeconds()].map(pad) }
}

interface Props extends InputHTMLAttributes<HTMLInputElement> {
  kind?: TemporalKind
  value: string
  onPick: (value: string) => void
  onCancel?: () => void
}

function Segment({ label, value, min, max, change }: {
  label: string; value: number; min: number; max: number; change: (n: number) => void
}) {
  const [draft, setDraft] = useState<string>()
  // 切换月份、点“现在”或“零点”时清掉尚未输完的数字。
  useLayoutEffect(() => {
    if (draft !== undefined && Number(draft) !== value) setDraft(undefined)
  }, [value])
  const step = (delta: number) => {
    setDraft(undefined)
    const next = value + delta
    change(next > max ? min : next < min ? max : next)
  }
  const size = String(max).length
  return <div className="tb-segment">
    {min === 0 && <span>{label}</span>}
    <input aria-label={label} inputMode="numeric" maxLength={size} value={draft ?? String(value).padStart(size,'0')}
      onFocus={e => e.currentTarget.select()} onClick={e => e.currentTarget.select()}
      onBlur={() => setDraft(undefined)}
      onChange={e => {
        const text = e.target.value
        if (!/^\d*$/.test(text) || Number(text) > max) return
        setDraft(text)
        if (text && Number(text) >= min) change(Number(text))
      }}
      onKeyDown={e => {
        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
          e.preventDefault()
          step(e.key === 'ArrowUp' ? 1 : -1)
        }
      }} />
  </div>
}

function TimeColumn({ label, value, max, change }: {
  label: string; value: number; max: number; change: (n: number) => void
}) {
  const list = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = list.current!
    const selected = el.children[value] as HTMLElement
    el.scrollTop = selected.offsetTop - (el.clientHeight - selected.offsetHeight) / 2
  }, [value])

  return <div className="tb-time-column">
    <Segment label={label} value={value} min={0} max={max} change={change} />
    <div ref={list} className="tb-clock-list" role="group" aria-label={'选择' + label}>
      {Array.from({length: max + 1}, (_, n) =>
        <button key={n} aria-label={pad(n)+label} aria-pressed={n === value}
          onClick={() => change(n)}>{pad(n)}</button>)}
    </div>
  </div>
}

export default function TableTemporalInput({ kind, onPick, onCancel, ...input }: Props) {
  const anchor = useRef<HTMLInputElement>(null)
  const [open, setOpen] = useState(false)
  return <>
    <input {...input} ref={anchor} onFocus={() => setOpen(true)} onClick={() => setOpen(true)}
      onBlur={e => {
        if (e.relatedTarget instanceof Element && e.relatedTarget.closest('.tb-temporal')) return
        setOpen(false)
        input.onBlur?.(e)
      }}
      onKeyDown={e => {
        if (e.key === 'Escape') setOpen(false)
        input.onKeyDown?.(e)
      }} />
    {open && kind && !input.disabled && anchor.current && <Picker key={input.value} kind={kind}
      anchor={anchor.current} value={input.value}
      apply={value => { setOpen(false); onPick(value) }}
      cancel={() => { setOpen(false); onCancel?.() }} />}
  </>
}

function Picker({ kind, value, anchor, apply, cancel }: {
  kind: TemporalKind; value: string; anchor: HTMLInputElement; apply: (value: string) => void; cancel: () => void
}) {
  const panel = useRef<HTMLDivElement>(null)
  const today = nowParts()
  // 直接编辑数据库显示的年月日与时分秒，不经 JS 时区转换。保留小数秒与偏移量。
  const date = value.match(/^(\d{4}-\d\d-\d\d)/)?.[1]
  const clock = value.match(/(?:^|[ T])([01]\d|2[0-3]):([0-5]\d)(?::([0-5]\d))?(.*)$/)
  const [selected, setSelected] = useState(date && !date.includes('-00') ? date : today.date)
  const [time, setTime] = useState(clock ? [clock[1], clock[2], clock[3] ?? '00'] : today.time)
  const units = ['时', '分', '秒']
  function chooseTime(index: number, n: number) {
    picked.current = true
    setTime(time.map((v,j) => index === j ? pad(n) : v))
  }
  const [suffix, setSuffix] = useState(clock?.[4] ?? '')
  const [year, month] = selected.split('-').map(Number)
  const [view, setView] = useState(year * 12 + month - 1)
  const y = Math.floor(view / 12), m = view % 12 + 1
  const cursor = new Date(0)
  cursor.setUTCFullYear(y, m-1, 1)
  const offset = (cursor.getUTCDay()+6)%7
  cursor.setUTCFullYear(y, m, 0)
  const days = cursor.getUTCDate()
  const result = [kind !== 'time' && selected, kind !== 'date' && time.join(':') + suffix].filter(Boolean).join(' ')

  useLayoutEffect(() => {
    const el = panel.current!
    function position() {
      const rect = anchor.getBoundingClientRect()
      const top = rect.bottom + 6 + el.offsetHeight <= innerHeight ? rect.bottom + 6 : rect.top - el.offsetHeight - 6
      el.style.top = Math.max(6, Math.min(top, innerHeight - el.offsetHeight - 6)) + 'px'
      el.style.left = Math.max(6, Math.min(rect.left, innerWidth - el.offsetWidth - 6)) + 'px'
    }
    position()
    window.addEventListener('resize', position)
    window.addEventListener('scroll', position, true)
    return () => {
      window.removeEventListener('resize', position)
      window.removeEventListener('scroll', position, true)
    }
  }, [anchor, view])
  const preferredDay = useRef(Number(selected.slice(-2)))
  function setMonth(year: number, month: number) {
    const last = new Date(0)
    last.setUTCFullYear(year, month, 0)
    const day = Math.min(preferredDay.current, last.getUTCDate())
    setSelected(dateText(year, month, day))
    setView(year*12+month-1)
    picked.current = true
  }

  const picked = useRef(false)
  useLayoutEffect(() => {
    function accept(e: KeyboardEvent) {
      if (e.key !== 'Enter' || !picked.current || e.isComposing) return
      e.preventDefault()
      e.stopPropagation()
      apply(result)
    }
    anchor.addEventListener('keydown', accept)
    return () => anchor.removeEventListener('keydown', accept)
  }, [anchor, result, apply])

  function resetClock(parts: string[]) {
    picked.current = true
    setTime(parts)
    setSuffix(old => old.replace(/^\.\d+/, fraction => fraction.replace(/\d/g, '0')))
  }

  function now() {
    picked.current = true
    const current = nowParts()
    preferredDay.current = Number(current.date.slice(-2))
    setSelected(current.date)
    resetClock(current.time)
    const [year, month] = current.date.split('-').map(Number)
    setView(year*12 + month-1)
  }

  return createPortal(<div ref={panel} className="tb-temporal" data-kind={kind} role="dialog" aria-label={kind === 'date' ? '选择日期' : kind === 'time' ? '选择时间' : '选择日期和时间'}
    onBlur={e => {
      if (e.relatedTarget !== anchor && !e.currentTarget.contains(e.relatedTarget)) cancel()
    }}
    onKeyDown={e => {
      e.stopPropagation()
      if (e.key === 'Escape') cancel()
      if (e.key === 'Enter') { e.preventDefault(); apply(result) }
    }}
    onMouseDown={e => { e.stopPropagation(); if (!(e.target instanceof HTMLInputElement)) e.preventDefault() }} onClick={e => e.stopPropagation()}
    onDoubleClick={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}>
    <div className="tb-temporal-body">
      {kind !== 'time' && <div className="tb-calendar">
        <div className="tb-calendar-head">
          <button aria-label="上个月" disabled={view <= 12} onClick={() => setView(view-1)}><ChevronLeft size={16}/></button>
          <div className="tb-month-fields">
            <Segment label="年份" value={y} min={1} max={9999} change={year => setMonth(year,m)}/>年
            <Segment label="月份" value={m} min={1} max={12} change={month => setMonth(y,month)}/>月
          </div>
          <button aria-label="下个月" disabled={view >= 119999} onClick={() => setView(view+1)}><ChevronRight size={16}/></button>
        </div>
        <div className="tb-calendar-grid">
          {[...'一二三四五六日'].map(day => <span key={day}>{day}</span>)}
          {Array.from({length: days}, (_, i) => {
            const day = dateText(y, m, i+1)
            return <button key={day} style={i===0 ? {gridColumnStart:offset+1} : undefined}
              aria-label={day} aria-pressed={selected===day} aria-current={day===today.date ? 'date' : undefined}
              onClick={() => { picked.current = true; preferredDay.current = i+1; setSelected(day) }}>{i+1}</button>
          })}
        </div>
      </div>}
      {kind !== 'date' && <div className="tb-clock">
        {units.map((label,i) => <TimeColumn key={label} label={label}
          value={Number(time[i])} max={i===0 ? 23 : 59} change={n => chooseTime(i,n)} />)}
      </div>}
    </div>
    <div className="tb-temporal-actions">
      <button onClick={now}>{kind==='date' ? '今天' : '现在'}</button>
      {kind !== 'date' && <button onClick={() => resetClock(['00','00','00'])}>零点</button>}
      <output title={result}>{result}</output>
      <button onClick={cancel}>取消</button>
      <button className="tb-temporal-ok" onClick={() => apply(result)}>确定</button>
    </div>
  </div>, document.body)
}
