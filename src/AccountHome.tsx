import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { Archive, ArrowDown, ArrowUp, AtSign, ChevronDown, FolderInput, List, Play, RotateCcw, ScanLine, Search, SlidersHorizontal, UserRound, Users, X } from 'lucide-react'
import { formatDate, readableError, type Account, type AccountAction, type Group } from './api'
import { EmptyMessage, Field, FormFooter, InfoBox, Modal } from './components'
import './account.css'

export type AccountScope = 'all' | 'ungrouped' | 'archived' | `group:${string}`
type AccountSort = 'name' | 'domain' | 'lastOpened' | 'manual'
type History = '' | 'today' | 'week' | 'month' | 'never'
type ArchiveFilter = '' | 'active' | 'archived' | 'both'

const textOrder = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' })
const filterDefaults = {
  name: '', email: '', domain: '', group: '', archive: '' as ArchiveFilter, history: '' as History,
}
const sortOptions: Record<AccountSort, string> = {
  name: '账号名称', domain: '邮箱域名', lastOpened: '最近打开', manual: '手动排序',
}

interface AccountHomeProps {
  navigation: number
  accounts: Account[]
  groups: Group[]
  scope: AccountScope
  query: string
  loaded: boolean
  readonly: boolean
  compact: boolean
  setCompact: (compact: boolean) => void
  onScope: (scope: AccountScope) => void
  onScan: () => void
  onOperate: (action: AccountAction, ids: string[], groupId?: string | null) => Promise<void>
  onReorder: (ids: string[]) => Promise<void>
  groupActions?: ReactNode
}

export function emailDomain(email?: string | null) {
  const parts = email?.trim().toLowerCase().split('@')
  return parts?.length === 2 && parts[0] && parts[1] ? parts[1] : ''
}

function storedSort(): AccountSort {
  const value = localStorage.getItem('chromedesk.account-sort')
  return value && Object.hasOwn(sortOptions, value) ? value as AccountSort : 'name'
}

function timeOf(value?: number | null) {
  return value == null ? 0 : value < 1e11 ? value * 1000 : value
}

function inHistory(account: Account, history: History, now: Date) {
  if (!history) return true
  const time = timeOf(account.lastOpenedAt)
  if (history === 'never') return time === 0
  if (history === 'today') return time >= new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime()
  return time >= now.getTime() - (history === 'week' ? 7 : 30) * 86400000
}

function compareAccounts(a: Account, b: Account, sort: AccountSort, descending: boolean) {
  const compareName = textOrder.compare(a.name, b.name)
  let comparison = compareName
  if (sort === 'domain') {
    const first = emailDomain(a.email), second = emailDomain(b.email)
    if (!first !== !second) return first ? -1 : 1
    comparison = textOrder.compare(first, second)
  }
  if (sort === 'lastOpened') {
    if (!a.lastOpenedAt !== !b.lastOpenedAt) return a.lastOpenedAt ? -1 : 1
    comparison = timeOf(a.lastOpenedAt) - timeOf(b.lastOpenedAt)
  }
  if (sort === 'manual') comparison = (a.sortOrder ?? Number.MAX_SAFE_INTEGER) - (b.sortOrder ?? Number.MAX_SAFE_INTEGER)
  return (descending ? -comparison : comparison) || compareName || textOrder.compare(a.id, b.id)
}

export function AccountHome({ navigation, accounts, groups, scope, query, readonly, loaded, compact, setCompact, onScope, onScan, onOperate, onReorder, groupActions }: AccountHomeProps) {
  const [filters, setFilters] = useState(filterDefaults)
  const [advanced, setAdvanced] = useState(false)
  const [sort, setSort] = useState(storedSort)
  const [descending, setDescending] = useState(() => storedSort() === 'lastOpened')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [moveIds, setMoveIds] = useState<string[]>()
  const [targetGroup, setTargetGroup] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const lock = useRef(false)
  const groupMap = useMemo(() => new Map(groups.map(item => [item.id, item])), [groups])
  const domains = useMemo(() => [...new Set(accounts.map(item => emailDomain(item.email)).filter(Boolean))].sort(textOrder.compare), [accounts])
  const needle = query.trim().toLocaleLowerCase()
  const filtered = useMemo(() => {
    const now = new Date()
    const archive = scope === 'archived' ? 'archived' : filters.archive || 'active'
    const groupFilter = scope === 'ungrouped' || scope.startsWith('group:') ? '' : filters.group
    return accounts.filter(account => {
      if (archive !== 'both' && account.archived !== (archive === 'archived')) return false
      if (scope === 'ungrouped' && account.groupId) return false
      if (scope.startsWith('group:') && account.groupId !== scope.slice(6)) return false
      if (groupFilter === 'ungrouped' && account.groupId) return false
      if (groupFilter.startsWith('group:') && account.groupId !== groupFilter.slice(6)) return false
      const name = account.name.toLocaleLowerCase()
      const email = account.email?.toLocaleLowerCase() || ''
      if (filters.name && !name.includes(filters.name.trim().toLocaleLowerCase())) return false
      if (filters.email && !email.includes(filters.email.trim().toLocaleLowerCase())) return false
      if (filters.domain && (filters.domain === '__missing' ? Boolean(emailDomain(account.email)) : emailDomain(account.email) !== filters.domain)) return false
      if (!inHistory(account, filters.history, now)) return false
      return !needle || [name, email, account.profileDirectory.toLocaleLowerCase(), groupMap.get(account.groupId || '')?.name.toLocaleLowerCase()].some(value => value?.includes(needle))
    }).sort((a, b) => compareAccounts(a, b, sort, descending))
  }, [accounts, filters, needle, groupMap, scope, sort, descending])
  useEffect(() => {
    setFilters(current => current.group || current.archive ? { ...current, group: '', archive: '' } : current)
    setSelected(new Set())
  }, [navigation])
  useEffect(() => { setSelected(new Set()); setError('') }, [scope, query])
  const activeFilterCount = Object.values(filters).filter(Boolean).length
  const chosen = filtered.filter(item => selected.has(item.id))
  const opening = chosen.filter(item => !item.archived && item.available).map(item => item.id)
  const active = chosen.filter(item => !item.archived).map(item => item.id)
  const archived = chosen.filter(item => item.archived).map(item => item.id)

  function changeFilter<Key extends keyof typeof filterDefaults>(key: Key, value: typeof filterDefaults[Key]) {
    setFilters(current => ({ ...current, [key]: value }))
    setSelected(new Set())
  }
  function resetFilters() {
    setFilters(filterDefaults)
    setSelected(new Set())
  }
  function changeSort(value: AccountSort) {
    localStorage.setItem('chromedesk.account-sort', value)
    setSort(value)
    setDescending(value === 'lastOpened')
  }
  async function run(action: () => Promise<void>, onSuccess?: () => void) {
    if (readonly || lock.current) return
    lock.current = true
    setBusy(true)
    setError('')
    try { await action(); onSuccess?.() }
    catch (caught) { setError(readableError(caught)) }
    finally { lock.current = false; setBusy(false) }
  }
  function operate(action: AccountAction, ids: string[], groupId?: string | null) {
    void run(() => onOperate(action, ids, groupId), () => {
      if (action !== 'open') setSelected(new Set())
      if (action === 'move') setMoveIds(undefined)
    })
  }
  function showMove(ids: string[]) {
    setError('')
    setTargetGroup('')
    setMoveIds(ids)
  }
  function moveInOrder(index: number, offset: number) {
    const target = index + offset
    if (target < 0 || target >= filtered.length) return
    const ordered = filtered.map(item => item.id)
    const next = ordered[target]
    ordered[target] = ordered[index]
    ordered[index] = next
    void run(() => onReorder(ordered))
  }

  return <>
    <div className="account-quick" aria-label="快速筛选账号">
      <span className="account-quick-label"><AtSign size={16} />邮箱域名</span>
      <DomainSelect id="quick-domain" value={filters.domain} domains={domains} onChange={value => changeFilter('domain', value)} />
      <label className="checkbox-label quick-ungrouped"><input type="checkbox" checked={scope === 'ungrouped' || filters.group === 'ungrouped'} onChange={event => {
        if (scope === 'ungrouped' || (event.target.checked && scope.startsWith('group:'))) onScope('all')
        changeFilter('group', event.target.checked ? 'ungrouped' : '')
      }} />仅未分组</label>
      <button type="button" className={`button compact advanced-toggle ${advanced ? 'is-pressed' : ''}`} aria-expanded={advanced} onClick={() => setAdvanced(current => !current)}>
        <SlidersHorizontal size={15} />高级筛选{activeFilterCount > 0 && <span className="filter-number">{activeFilterCount}</span>}<ChevronDown size={14} />
      </button>
      {activeFilterCount > 0 && <button type="button" className="text-button reset-account-filters" onClick={resetFilters}>清除筛选</button>}
    </div>
    {advanced && <section className="surface account-advanced" aria-label="高级筛选">
      <Field label="账号名称"><input value={filters.name} placeholder="包含关键词" onChange={event => changeFilter('name', event.target.value)} /></Field>
      <Field label="完整邮箱"><input value={filters.email} placeholder="包含关键词" onChange={event => changeFilter('email', event.target.value)} /></Field>
      <Field label="邮箱域名"><DomainSelect id="advanced-domain" value={filters.domain} domains={domains} onChange={value => changeFilter('domain', value)} /></Field>
      <Field label="分组"><select value={filters.group} onChange={event => {
        if (scope === 'ungrouped' || scope.startsWith('group:')) onScope('all')
        changeFilter('group', event.target.value)
      }}>
        <option value="">全部分组</option><option value="ungrouped">未分组</option>
        {groups.map(group => <option key={group.id} value={`group:${group.id}`}>{group.name}</option>)}
      </select></Field>
      <Field label="归档状态"><select value={scope === 'archived' ? 'archived' : filters.archive} disabled={scope === 'archived'} onChange={event => changeFilter('archive', event.target.value as ArchiveFilter)}>
        <option value="">跟随当前视图</option><option value="active">未归档</option><option value="archived">已归档</option><option value="both">全部状态</option>
      </select></Field>
      <Field label="最近打开（MultiChrome）"><select value={filters.history} onChange={event => changeFilter('history', event.target.value as History)}>
        <option value="">全部时间</option><option value="today">今天</option><option value="week">最近 7 天</option>
        <option value="month">最近 30 天</option><option value="never">从未打开</option>
      </select></Field>
    </section>}
    {error && !moveIds && <InfoBox error>{error}</InfoBox>}
    <section className="surface account-list" aria-label="账号列表">
      <div className="table-heading">
        <div><h2>账号列表</h2><span className="table-count">{filtered.length} 个账号</span></div>
        <div className="table-actions">
          {groupActions}
          <label className="account-sort-control"><span>排序</span><select aria-label="账号排序" value={sort} onChange={event => changeSort(event.target.value as AccountSort)}>
            {Object.entries(sortOptions).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select></label>
          {sort !== 'manual' && <button type="button" className="icon-button density-button" aria-label={descending ? '当前降序，切换升序' : '当前升序，切换降序'} title={descending ? '当前降序' : '当前升序'} onClick={() => setDescending(current => !current)}>{descending ? <ArrowDown size={16} /> : <ArrowUp size={16} />}</button>}
          <button type="button" className={`icon-button density-button ${compact ? 'is-pressed' : ''}`} aria-label="紧凑列表" title="紧凑列表" aria-pressed={compact} onClick={() => setCompact(!compact)}><List size={18} /></button>
        </div>
      </div>
      {sort === 'manual' && filtered.length > 0 && <div className="account-manual-hint">使用每行的上下箭头调整并保存此列表顺序。</div>}
      {chosen.length > 0 && <div className="batch-toolbar" aria-label="批量账号操作">
        <strong>已选 {chosen.length} 项</strong>
        {active.length > 0 && <button className="button compact primary" disabled={readonly || busy || !opening.length} onClick={() => operate('open', opening)}><Play size={14} />打开选中 ({opening.length})</button>}
        {active.length > 0 && <button className="button compact" disabled={readonly || busy} onClick={() => showMove(active)}><FolderInput size={15} />移动分组 ({active.length})</button>}
        {active.length > 0 && <button className="button compact" disabled={readonly || busy} onClick={() => operate('archive', active)}><Archive size={15} />归档选中 ({active.length})</button>}
        {archived.length > 0 && <button className="button compact" disabled={readonly || busy} onClick={() => operate('restore', archived)}><RotateCcw size={15} />恢复选中 ({archived.length})</button>}
        <button className="icon-button batch-clear" title="清空账号选择" aria-label="清空账号选择" onClick={() => setSelected(new Set())}><X size={17} /></button>
      </div>}
      {filtered.length > 0 ? <AccountTable rows={filtered} groups={groupMap} selected={selected} setSelected={setSelected} compact={compact}
        readonly={readonly || busy} manual={sort === 'manual'} operate={operate} onMove={showMove} onReorder={moveInOrder} />
        : <EmptyMessage
          icon={needle || activeFilterCount ? <Search size={24} /> : scope === 'archived' ? <Archive size={24} /> : <Users size={24} />}
          title={!loaded ? '正在读取本机账号' : (needle || activeFilterCount) ? '没有符合条件的账号' : scope === 'archived' ? '暂无已归档账号' : accounts.length ? '当前列表没有账号' : '尚未发现本机 Chrome 账号'}
          description={!loaded ? 'MultiChrome 正在读取 Chrome Profile。' : (needle || activeFilterCount) ? '调整搜索词或筛选条件后重试。' : scope === 'archived' ? '归档后的账号可从此处恢复。' : accounts.length ? '可切换视图或将其他账号移动到这里。' : '扫描 Chrome 可查看和打开本机 Profile。'}
          actions={loaded && !accounts.length && !needle && !activeFilterCount && scope === 'all'
            ? <button className="button primary" onClick={onScan}><ScanLine size={16} />扫描 Chrome</button> : activeFilterCount > 0 ? <button className="button compact" onClick={resetFilters}>清除筛选</button> : undefined}
        />}
    </section>
    {moveIds && <Modal title="移动账号分组" description={`为 ${moveIds.length} 个账号设置分组。`} icon={<FolderInput size={20} />} onClose={() => { if (!busy) setMoveIds(undefined) }}>
      <form className="form" onSubmit={event => { event.preventDefault(); operate('move', moveIds, targetGroup || null) }}>
        <Field label="目标分组"><select autoFocus value={targetGroup} onChange={event => setTargetGroup(event.target.value)}>
          <option value="">未分组</option>
          {groups.map(group => <option key={group.id} value={group.id}>{group.name}</option>)}
        </select></Field>
        {error && <InfoBox error>{error}</InfoBox>}
        <FormFooter busy={busy} submit="移动账号" onClose={() => { if (!busy) setMoveIds(undefined) }} />
      </form>
    </Modal>}
  </>
}

function DomainSelect({ id, value, domains, onChange }: { id: string; value: string; domains: string[]; onChange: (value: string) => void }) {
  return <select id={id} aria-label={id === 'quick-domain' ? '快速筛选邮箱域名' : '高级筛选邮箱域名'} value={value} onChange={event => onChange(event.target.value)}>
    <option value="">全部域名</option>
    {domains.map(domain => <option key={domain} value={domain}>{domain}</option>)}
    <option value="__missing">未识别邮箱域名</option>
  </select>
}

interface AccountTableProps {
  rows: Account[]
  groups: Map<string, Group>
  selected: Set<string>
  setSelected: (ids: Set<string>) => void
  compact: boolean
  readonly: boolean
  manual: boolean
  operate: (action: AccountAction, ids: string[]) => void
  onMove: (ids: string[]) => void
  onReorder: (index: number, offset: number) => void
}
function AccountTable({ rows, groups, selected, setSelected, compact, readonly, manual, operate, onMove, onReorder }: AccountTableProps) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const allCheckbox = useRef<HTMLInputElement>(null)
  const size = compact ? 43 : 55
  const visibleCount = rows.reduce((count, row) => count + Number(selected.has(row.id)), 0)
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => size, overscan: 8 })
  useEffect(() => virtual.measure(), [size, virtual])
  useEffect(() => { if (allCheckbox.current) allCheckbox.current.indeterminate = visibleCount > 0 && visibleCount < rows.length }, [visibleCount, rows.length])
  function toggle(account: Account, checked: boolean) {
    const next = new Set(rows.filter(item => selected.has(item.id)).map(item => item.id))
    if (checked) next.add(account.id)
    else next.delete(account.id)
    setSelected(next)
  }
  return <div className={`table account-table ${compact ? 'account-compact' : ''} ${manual ? 'account-manual' : ''}`} role="table" aria-label="Chrome 账号" aria-rowcount={rows.length + 1}>
    <div className="account-table-grid account-table-header" role="row">
      <div role="columnheader"><input ref={allCheckbox} type="checkbox" aria-label="选择全部可见账号" checked={visibleCount === rows.length}
        onChange={event => setSelected(event.target.checked ? new Set(rows.map(item => item.id)) : new Set())} /></div>
      <div role="columnheader">账号名称</div><div role="columnheader" className="account-email">邮箱</div>
      <div role="columnheader" className="account-group">分组</div><div role="columnheader" className="account-history" title="通过 MultiChrome 打开的时间">最近打开</div>
      <div role="columnheader" className="account-actions">操作</div>
    </div>
    <div ref={scrollRef} role="rowgroup" className="table-scroll">
      <div className="table-virtual" style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(row => {
          const item = rows[row.index], group = groups.get(item.groupId || '')
          const openable = item.available && !item.archived
          const selectedRow = selected.has(item.id)
          return <div role="row" aria-rowindex={row.index + 2} aria-selected={selectedRow} key={item.id}
            className={`table-row account-table-grid ${selectedRow ? 'row-selected' : ''}`}
            style={{ minHeight: row.size, transform: `translateY(${row.start}px)` }}
            onDoubleClick={event => { if (openable && !readonly && event.target instanceof Element && !event.target.closest('button,input')) operate('open', [item.id]) }}>
            <div role="cell"><input type="checkbox" aria-label={`选择账号 ${item.name}`} checked={selectedRow} onChange={event => toggle(item, event.target.checked)} /></div>
            <div role="cell" className="account-name">
              <span className="account-avatar" aria-hidden="true"><UserRound size={17} /></span>
              <span className="entry-copy"><strong title={item.name}>{item.name}</strong><span title={`${item.userDataDir}\\${item.profileDirectory}`}>{item.profileDirectory}{!item.available ? ' · 资料不可用' : ''}</span></span>
              {item.archived && <span className="tag account-archived-label">已归档</span>}
            </div>
            <div role="cell" className="account-email" title={item.email || undefined}>{item.email || <span className="muted">—</span>}</div>
            <div role="cell" className="account-group">{group ? <span className="group-label" title={group.name} style={{ '--group-color': group.color } as CSSProperties}><i />{group.name}</span> : <span className="muted">未分组</span>}</div>
            <div role="cell" className="account-history tabular">{item.lastOpenedAt ? formatDate(item.lastOpenedAt) : '—'}</div>
            <div role="cell" className="account-actions">
              {manual && <>
                <button type="button" className="icon-button" title="向上移动" aria-label={`向上移动 ${item.name}`} disabled={readonly || row.index === 0} onClick={() => onReorder(row.index, -1)}><ArrowUp size={15} /></button>
                <button type="button" className="icon-button" title="向下移动" aria-label={`向下移动 ${item.name}`} disabled={readonly || row.index === rows.length - 1} onClick={() => onReorder(row.index, 1)}><ArrowDown size={15} /></button>
              </>}
              {item.archived
                ? <button type="button" className="button compact" disabled={readonly} aria-label={`恢复 ${item.name}`} onClick={() => operate('restore', [item.id])}><RotateCcw size={14} />恢复</button>
                : <>
                  <button type="button" className="button compact account-open" disabled={readonly || !openable} title={!openable ? '此 Chrome Profile 当前不可用' : undefined} aria-label={`打开账号 ${item.name}`} onClick={() => operate('open', [item.id])}><Play size={14} />打开</button>
                  <button type="button" className="icon-button account-group-action" disabled={readonly} title="移动分组" aria-label={`移动分组 ${item.name}`} onClick={() => onMove([item.id])}><FolderInput size={15} /></button>
                  <button type="button" className="icon-button" disabled={readonly} title="归档账号" aria-label={`归档 ${item.name}`} onClick={() => operate('archive', [item.id])}><Archive size={15} /></button>
                </>}
            </div>
          </div>
        })}
      </div>
    </div>
  </div>
}
