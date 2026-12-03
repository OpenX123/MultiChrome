import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  Activity, AppWindow, Archive, ArrowDownToLine, ChevronDown, ChevronUp, Clock3, Ellipsis,
  Folder, FolderInput, Folders, Grid2X2, Layers, LayoutGrid, List, Monitor, PanelLeft,
  Play, Plus, RefreshCw, ScanLine, Search, Settings2, Square, SunMoon, Users, X,
} from 'lucide-react'
import { account, api, backupProgress, chooseFile, desktop, emptyState, formatDate, isActive, readableError, type AccountAction, type Action, type AppState, type Candidate, type Environment, type Group, type Settings, type Theme } from './api'
import { AccountHome, type AccountScope } from './AccountHome'
import { BrandMark, EmptyArtwork, EmptyMessage, InfoBox, StatusBadge } from './components'
import { AppDialog, type DialogState } from './dialogs'
import { BackupPanel, EnvironmentDetails, JobsPanel, SettingsPanel, WorkspacePanel } from './panels'

type Scope = 'all' | 'active' | 'inactive' | 'ungrouped' | `group:${string}`
type Page = 'accounts' | 'environments' | 'workspace' | 'backup' | 'settings'
type Notice = { text: string; error?: boolean }

const operations: Record<Action, string> = { start: '启动', close: '正常关闭', focus: '定位', forceClose: '强制结束' }
const hasTheme = (value: unknown): value is Theme => value === 'system' || value === 'light' || value === 'dark'

export function App() {
  const [localData, setLocalData] = useState<AppState>(emptyState)
  const [loaded, setLoaded] = useState(!desktop)
  const [connectionError, setConnectionError] = useState('')
  const [notice, setNotice] = useState<Notice>()
  const [page, setPage] = useState<Page>('accounts')
  const [scope, setScope] = useState<Scope>('all')
  const [accountScope, setAccountScope] = useState<AccountScope>('all')
  const [accountNavigation, setAccountNavigation] = useState(0)
  const [query, setQuery] = useState('')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [drawerId, setDrawerId] = useState<string>()
  const [dialog, setDialog] = useState<DialogState>()
  const [jobsOpen, setJobsOpen] = useState(false)
  const [collapsed, setCollapsed] = useState(localStorage.getItem('chromedesk.sidebar') === 'collapsed')
  const [compact, setCompact] = useState(localStorage.getItem('chromedesk.compact') === 'true')
  const [themePreview, setThemePreview] = useState<Theme>(() => {
    const value = localStorage.getItem('chromedesk.preview-theme')
    return hasTheme(value) ? value : 'system'
  })
  const searchRef = useRef<HTMLInputElement>(null)
  const fetching = useRef(0)
  const data = localData
  const readonly = !desktop || !loaded
  const theme = readonly ? themePreview : data.settings.theme

  const refresh = useCallback(async () => {
    if (!desktop) return
    const version = ++fetching.current
    try {
      const result = await api<AppState>({ type: 'state' })
      if (version !== fetching.current) return
      setLocalData(result)
      setLoaded(true)
      setConnectionError('')
    } catch (error) {
      if (version !== fetching.current) return
      setConnectionError(readableError(error))
    }
  }, [])

  useEffect(() => {
    if (!desktop) return
    let running = false
    const tick = async () => {
      if (running) return
      running = true
      try { await refresh() } finally { running = false }
    }
    void tick()
    const timer = window.setInterval(tick, 1800)
    return () => window.clearInterval(timer)
  }, [refresh])
  useEffect(() => {
    document.documentElement.dataset.theme = theme
  }, [theme])
  useEffect(() => {
    localStorage.setItem('chromedesk.sidebar', collapsed ? 'collapsed' : 'expanded')
  }, [collapsed])
  useEffect(() => {
    localStorage.setItem('chromedesk.compact', String(compact))
  }, [compact])
  useEffect(() => {
    if (!notice) return
    const timer = window.setTimeout(() => setNotice(undefined), notice.error ? 8500 : 4200)
    return () => window.clearTimeout(timer)
  }, [notice])
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k' && !dialog) {
        event.preventDefault(); searchRef.current?.focus(); searchRef.current?.select()
      }
      if (event.key === 'Escape' && !dialog && !document.querySelector('details.menu-container[open]')) setDrawerId(undefined)
    }
    const closeMenu = (event: MouseEvent) => {
      for (const menu of document.querySelectorAll<HTMLDetailsElement>('details.menu-container[open]')) {
        if (event.target instanceof Node && !menu.contains(event.target)) menu.open = false
      }
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', closeMenu)
    return () => { window.removeEventListener('keydown', onKey); window.removeEventListener('pointerdown', closeMenu) }
  }, [dialog])

  const groupMap = useMemo(() => new Map(data.groups.map(group => [group.id, group])), [data.groups])
  const currentGroup = scope.startsWith('group:') ? groupMap.get(scope.slice(6)) : undefined
  const currentAccountGroup = accountScope.startsWith('group:') ? groupMap.get(accountScope.slice(6)) : undefined
  const count = data.environments.length
  const activeCount = data.environments.filter(item => isActive(item.status)).length
  const ungroupedCount = data.environments.filter(item => !item.groupId).length
  const windowCount = data.environments.reduce((total, item) => total + item.windows.length, 0)
  const accounts = data.accounts || []
  const activeAccounts = accounts.filter(item => !item.archived)
  const ungroupedAccounts = activeAccounts.filter(item => !item.groupId).length
  const visible = useMemo(() => {
    const search = query.trim().toLowerCase()
    return data.environments.filter(item => {
      if (scope === 'active' && !isActive(item.status)) return false
      if (scope === 'inactive' && isActive(item.status)) return false
      if (scope === 'ungrouped' && item.groupId) return false
      if (scope.startsWith('group:') && item.groupId !== scope.slice(6)) return false
      return !search || [item.name, account(item), item.manualAccountLabel, groupMap.get(item.groupId || '')?.name, ...item.profiles.flatMap(profile => [profile.name, profile.email])]
        .some(value => value?.toLowerCase().includes(search))
    })
  }, [data.environments, groupMap, scope, query])
  const chosenIds = visible.filter(item => selected.has(item.id)).map(item => item.id)
  const drawer = data.environments.find(item => item.id === drawerId)
  const outstanding = data.jobs.filter(item => ['queued', 'running', 'pending'].includes(item.state))
  const primaryJob = outstanding[0]
  const primaryProgress = primaryJob && backupProgress(primaryJob)
  const headings = {
    accounts: {
      title: currentAccountGroup?.name || (accountScope === 'archived' ? '已归档' : accountScope === 'ungrouped' ? '未分组' : '全部账号'),
      subtitle: accountScope === 'archived' ? '在这里恢复已归档的 Chrome 账号。' : '查找、分组和打开 Chrome Profile。',
    },
    environments: {
      title: '环境管理',
      subtitle: '按用户数据根目录管理 Chrome 窗口、工作区和备份。',
    },
    workspace: { title: '工作区', subtitle: '保存当前布局，或从快照继续工作。' },
    backup: { title: '备份与恢复', subtitle: '管理 MultiChrome 配置与 Chrome 数据的本地归档。' },
    settings: { title: '设置', subtitle: '调整外观、启动和窗口行为。' },
  }

  function announce(text: string) { setNotice({ text }) }
  function notifyError(error: unknown) { setNotice({ text: readableError(error), error: true }) }
  function showJobs() { setJobsOpen(true) }
  function writable() {
    if (!readonly) return true
    notifyError(!desktop ? '本机操作需要 MultiChrome Windows 桌面应用。' : '请等候 MultiChrome 完成本机连接。')
    return false
  }
  function openDialog(next: DialogState) {
    if (writable()) setDialog(next)
  }
  function navigate(next: Page, filter: Scope = 'all') {
    setPage(next); setScope(filter); setAccountScope('all'); setSelected(new Set()); setDrawerId(undefined); setQuery('')
  }
  function navigateAccounts(next: AccountScope) {
    setPage('accounts'); setAccountScope(next); setAccountNavigation(current => current + 1)
    setSelected(new Set()); setDrawerId(undefined); setQuery('')
  }
  function changeSearch(value: string) {
    if (page !== 'accounts' && page !== 'environments') { setPage('accounts'); setAccountScope('all') }
    setQuery(value); setSelected(new Set()); setDrawerId(undefined)
  }
  async function operateAccounts(action: AccountAction, ids: string[], groupId?: string | null) {
    if (!ids.length || !writable()) return
    const result = await api({ type: 'operateAccounts', action, ids, groupId })
    await refresh()
    if (result?.jobId) showJobs()
    const message: Record<AccountAction, string> = { open: `已提交 ${ids.length} 个账号的打开请求`, archive: `已归档 ${ids.length} 个账号`, restore: `已恢复 ${ids.length} 个账号`, move: `已更新 ${ids.length} 个账号的分组` }
    announce(result?.message || message[action])
  }
  async function saveAccountOrder(ids: string[]) {
    if (!writable()) return
    await api({ type: 'reorderAccounts', ids })
    await refresh()
    announce('账号顺序已保存')
  }
  async function operate(action: Action, ids: string[], windowHandle?: string) {
    if (!ids.length || !writable()) return
    const result = await api({ type: 'operate', action, ids, windowHandle })
    await refresh()
    if (result?.jobId) showJobs()
    announce(`已提交${operations[action]}请求`)
  }
  function focus(item: Environment, windowHandle?: string) {
    if (!writable()) return
    if (!windowHandle && item.windows.length > 1) { setDialog({ kind: 'windows', id: item.id }); return }
    void operate('focus', [item.id], windowHandle || item.windows[0]?.handle).catch(notifyError)
  }
  async function importShortcut() {
    if (!writable()) return
    try {
      const path = await chooseFile('lnk')
      if (!path) return
      const result = await api<Candidate>({ type: 'importShortcut', path })
      setDialog({ kind: 'environment', initial: { name: result.name, userDataDir: result.userDataDir, chromeExePath: result.chromeExePath, launchProfileDir: result.launchProfileDir } })
    } catch (error) { notifyError(error) }
  }
  function groupBatch(action: 'start' | 'close', group: Group) {
    const targets = data.environments.filter(item => item.groupId === group.id).map(item => item.id)
    if (action === 'close') { requestClose(targets, `分组「${group.name}」的 ${targets.length} 个数据根目录`); return }
    openDialog({ kind: 'confirm', title: `${operations[action]}整个分组`, description: `分组「${group.name}」中的 ${targets.length} 个环境将加入${operations[action]}队列。`, submit: operations[action], action: () => operate(action, targets) })
  }
  function requestClose(ids: string[], targets: string) {
    openDialog({ kind: 'confirm', title: '正常关闭 Chrome 环境', description: `将请求关闭${targets}下的 Chrome。同一数据根目录中的其他 Profile 窗口也可能关闭。`, submit: '正常关闭环境', action: () => operate('close', ids) })
  }
  function removeGroup(group: Group) {
    openDialog({ kind: 'confirm', title: '移除分组', description: `移除「${group.name}」后，其中的账号和环境将归入未分组。`, submit: '移除分组', action: async () => {
      await api({ type: 'removeGroup', id: group.id }); await refresh(); navigate(page === 'environments' ? 'environments' : 'accounts'); announce('分组已移除')
    } })
  }
  async function saveSettings(settings: Settings) {
    if (!writable()) return
    await api({ type: 'saveSettings', settings }); await refresh(); announce('设置已保存')
  }
  async function setTheme(next: Theme) {
    if (readonly) { setThemePreview(next); localStorage.setItem('chromedesk.preview-theme', next) }
    else await saveSettings({ ...data.settings, theme: next })
  }
  function restoreWorkspace(itemId: string) {
    const item = data.snapshots.find(snapshot => snapshot.id === itemId)
    if (!item) return
    openDialog({ kind: 'confirm', title: '恢复工作区', description: `恢复「${item.name}」中的运行环境和可匹配的窗口位置。`, submit: '恢复工作区', action: async () => {
      const result = await api({ type: 'restoreSnapshot', id: item.id }); await refresh()
      if (result?.jobId) showJobs()
      announce('已提交工作区恢复')
    } })
  }
  const heading = headings[page]
  const currentGroupCount = currentGroup ? data.environments.filter(item => item.groupId === currentGroup.id).length : 0

  return <div className={`application ${collapsed ? 'sidebar-collapsed' : ''}`}>
    <header className="app-header">
      <div className="branding">
        <button className="brand-button" aria-label="MultiChrome 首页" onClick={() => navigateAccounts('all')}><BrandMark /><strong>MultiChrome</strong></button>
      </div>
      <div className="header-main">
        <button type="button" className="icon-button sidebar-toggle" aria-controls="app-sidebar" aria-expanded={!collapsed}
          aria-label={collapsed ? '展开侧栏' : '折叠侧栏'} title={collapsed ? '展开侧栏' : '折叠侧栏'} onClick={() => setCollapsed(current => !current)}>
          <PanelLeft size={17} />
        </button>
        <label className="search"><Search size={17} /><input aria-label={page === 'environments' ? '搜索环境' : '搜索账号'} ref={searchRef} placeholder={page === 'environments' ? '搜索环境、账号或分组' : '搜索账号名称、邮箱或 Profile'} value={query} onChange={event => changeSearch(event.target.value)} />
          {query ? <button type="button" className="icon-button" title="清空搜索" aria-label="清空搜索" onClick={() => changeSearch('')}><X size={15} /></button> : <kbd>Ctrl K</kbd>}
        </label>
        <div className="header-utilities">
          <span className="connection"><i />{!desktop ? '网页预览' : connectionError ? '连接异常' : loaded ? '本机工作区' : '正在连接'}</span>
          <button className="icon-button theme-button" title="切换主题" aria-label="切换主题" onClick={() => void setTheme(theme === 'light' ? 'dark' : theme === 'dark' ? 'system' : 'light').catch(notifyError)}><SunMoon size={18} /></button>
        </div>
      </div>
    </header>
    <aside id="app-sidebar" className="sidebar" aria-label="主导航">
      <nav className="sidebar-scroll">
        <div className="nav-heading">Chrome 账号</div>
        <NavButton icon={<Users />} label="全部账号" count={activeAccounts.length} active={page === 'accounts' && accountScope === 'all'} onClick={() => navigateAccounts('all')} />
        <NavButton icon={<Folder />} label="未分组" count={ungroupedAccounts} active={page === 'accounts' && accountScope === 'ungrouped'} onClick={() => navigateAccounts('ungrouped')} />
        <NavButton icon={<Archive />} label="已归档" count={accounts.length - activeAccounts.length} active={page === 'accounts' && accountScope === 'archived'} onClick={() => navigateAccounts('archived')} />
        <div className="nav-heading group-nav-heading">分组<button className="icon-button" title="新建分组" aria-label="新建分组" onClick={() => openDialog({ kind: 'group' })}><Plus size={17} /></button></div>
        {data.groups.map(group => <NavButton key={group.id} icon={<span className="group-dot" style={{ backgroundColor: group.color }} />} label={group.name}
          count={activeAccounts.filter(item => item.groupId === group.id).length} active={page === 'accounts' && accountScope === `group:${group.id}`} onClick={() => navigateAccounts(`group:${group.id}`)} />)}
        <div className="nav-heading management-nav-heading">管理</div>
        <NavButton icon={<AppWindow />} label="环境管理" active={page === 'environments'} onClick={() => navigate('environments')} />
        <NavButton icon={<Layers />} label="工作区" active={page === 'workspace'} onClick={() => navigate('workspace')} />
        <NavButton icon={<Archive />} label="备份与恢复" active={page === 'backup'} onClick={() => navigate('backup')} />
        <NavButton icon={<Settings2 />} label="设置" active={page === 'settings'} onClick={() => navigate('settings')} />
      </nav>
    </aside>
    <main className={`main ${page === 'environments' ? 'environment-page' : page === 'accounts' ? 'account-page' : ''}`}>
      <div className="page-title">
        <div><h1>{heading.title}</h1><p>{heading.subtitle}</p></div>
        {page === 'accounts' && <div className="page-actions"><button className="button" onClick={() => openDialog({ kind: 'scan' })}><ScanLine size={17} />扫描 Chrome</button></div>}
        {page === 'environments' && <div className="page-actions">
          {data.snapshots.length > 0 && <button className="button resume-button" onClick={() => openDialog({ kind: 'snapshots', restore: true })}><Layers size={16} />恢复工作区</button>}
          <button className="button" onClick={() => openDialog({ kind: 'scan' })}><ScanLine size={17} /><span>扫描 Chrome</span></button>
          <button className="button primary" onClick={() => openDialog({ kind: 'environment', initial: currentGroup ? { groupId: currentGroup.id } : undefined })}><Plus size={18} /><span>添加环境</span></button>
          <Menu title="更多接入和工作区操作">
            <button onClick={() => void importShortcut()}><FolderInput size={16} />导入快捷方式</button>
            <button onClick={() => openDialog({ kind: 'snapshots', restore: true })}><Layers size={16} />恢复上次工作区</button>
          </Menu>
        </div>}
      </div>
      {connectionError && <InfoBox error>{connectionError}<button className="text-button" onClick={() => void refresh()}><RefreshCw size={14} />重新连接</button></InfoBox>}
      {page === 'environments' && data.scanError && <InfoBox error>Chrome 状态刷新失败：{data.scanError}</InfoBox>}
      {page === 'accounts' && <AccountHome navigation={accountNavigation} accounts={accounts} groups={data.groups} scope={accountScope} query={query} loaded={loaded} readonly={readonly}
        compact={compact} setCompact={setCompact} onScope={setAccountScope} onScan={() => openDialog({ kind: 'scan' })} onOperate={operateAccounts} onReorder={saveAccountOrder}
        groupActions={currentAccountGroup && <Menu title="当前账号分组操作" label="当前分组">
          <button onClick={() => openDialog({ kind: 'group', group: currentAccountGroup })}><Settings2 size={16} />编辑分组</button>
          <button onClick={() => removeGroup(currentAccountGroup)}><X size={16} />移除分组</button>
        </Menu>} />}
      {page === 'environments' && <>
        <div className="metrics">
          <Metric icon={<LayoutGrid />} count={count} label="已管理环境" onClick={() => navigate('environments')} />
          <Metric icon={<Activity />} count={activeCount} label="运行环境" variant="green" onClick={() => navigate('environments', 'active')} />
          <Metric icon={<AppWindow />} count={windowCount} label="可见窗口" variant="blue" onClick={() => navigate('environments', 'active')} />
        </div>
        <section className="surface environments" aria-label="环境列表">
          <div className="table-heading">
            <div><h2>环境列表</h2><span className="table-count">{visible.length} 个环境</span></div>
            <div className="table-actions">
              <select className="environment-scope" aria-label="筛选环境范围" value={scope} onChange={event => { setScope(event.target.value as Scope); setSelected(new Set()); setDrawerId(undefined) }}>
                <option value="all">全部环境</option><option value="active">运行中</option><option value="inactive">未运行</option><option value="ungrouped">未分组 ({ungroupedCount})</option>
                {data.groups.map(group => <option key={group.id} value={`group:${group.id}`}>{group.name}</option>)}
              </select>
              {currentGroup && <Menu title="当前分组操作" label="当前分组">
                <button disabled={!currentGroupCount} onClick={() => groupBatch('start', currentGroup)}><Play size={16} />启动本组 ({currentGroupCount})</button>
                <button disabled={!currentGroupCount} onClick={() => groupBatch('close', currentGroup)}><Square size={16} />关闭本组 ({currentGroupCount})</button>
                <button disabled={!currentGroupCount} onClick={() => openDialog({ kind: 'arrange', ids: data.environments.filter(item => item.groupId === currentGroup.id).map(item => item.id) })}><Grid2X2 size={16} />排列本组 ({currentGroupCount})</button>
                <button onClick={() => openDialog({ kind: 'group', group: currentGroup })}><Settings2 size={16} />编辑分组</button>
                <button onClick={() => removeGroup(currentGroup)}><X size={16} />移除分组</button>
              </Menu>}
              <button className={`icon-button density-button ${compact ? 'is-pressed' : ''}`} aria-label="紧凑列表" title="紧凑列表" aria-pressed={compact} onClick={() => setCompact(current => !current)}><List size={18} /></button>
            </div>
          </div>
          {chosenIds.length > 0 && <div className="batch-toolbar" aria-label="批量操作">
            <strong>已选 {chosenIds.length} 项</strong>
            <button className="button compact" disabled={readonly} onClick={() => void operate('start', chosenIds).catch(notifyError)}><Play size={15} />启动选中</button>
            <button className="button compact" disabled={readonly} onClick={() => requestClose(chosenIds, `选中的 ${chosenIds.length} 个数据根目录`)}><Square size={15} />关闭选中</button>
            <button className="button compact" disabled={readonly} onClick={() => openDialog({ kind: 'move', ids: chosenIds })}><FolderInput size={15} />移动分组</button>
            <button className="button compact" disabled={readonly} onClick={() => openDialog({ kind: 'arrange', ids: chosenIds })}><Grid2X2 size={15} />排列窗口</button>
            <Menu title="更多批量操作"><button disabled={readonly} onClick={() => openDialog({ kind: 'exportData', ids: chosenIds })}><Archive size={16} />备份选中环境</button></Menu>
            <button className="icon-button batch-clear" title="清空选择" aria-label="清空选择" onClick={() => setSelected(new Set())}><X size={17} /></button>
          </div>}
          <EnvironmentTable rows={visible} groups={groupMap} compact={compact} readonly={readonly} selected={selected} drawerId={drawerId}
            setSelected={setSelected} openDetail={id => setDrawerId(id)} openDialog={openDialog}
            operate={(action, ids) => void operate(action, ids).catch(notifyError)} closeEnvironment={item => requestClose([item.id], `「${item.name}」数据根目录`)} forceClose={id => operate('forceClose', [id])} focus={focus}
            empty={count === 0 && scope === 'all' && !query ? <div className="start-empty">
              <EmptyArtwork /><h3>{loaded ? '添加你的第一个环境' : '正在读取本机环境'}</h3>
              <p>扫描 Chrome 数据目录与 Profile，或手动添加环境。</p>
              <div className="empty-actions"><button className="button primary" onClick={() => openDialog({ kind: 'scan' })}><ScanLine size={17} />扫描 Chrome</button>
                <button className="button" onClick={() => void importShortcut()}><ArrowDownToLine size={16} />导入快捷方式</button></div>
            </div> : <EmptyMessage icon={query ? <Search size={24} /> : <Folders size={24} />} title={query ? '没有匹配的环境' : '这里暂无环境'} description={query ? '试试其他环境名称、账号备注或分组关键词。' : '环境符合此筛选条件时会显示在这里。'} actions={query ? <button className="button compact" onClick={() => changeSearch('')}>清空搜索</button> : undefined} />}
          />
        </section>
      </>}
      {page === 'workspace' && <WorkspacePanel data={data} onDialog={openDialog} readonly={readonly} onRestore={restoreWorkspace} />}
      {page === 'backup' && <BackupPanel data={data} onDialog={openDialog} readonly={readonly} rollback={async () => {
        const result = await api({ type: 'rollbackConfig' }); await refresh(); if (result?.jobId) showJobs(); announce('已提交配置回退')
      }} />}
      {page === 'settings' && <SettingsPanel data={data} theme={theme} setTheme={setTheme} readonly={readonly} compact={compact} setCompact={setCompact} save={saveSettings}
        onBackup={() => openDialog({ kind: 'exportData' })} />}
    </main>
    <footer className="status-bar">
      <span className="status-bar-context"><Monitor size={14} />本机管理<span className="footer-divider" />{page === 'accounts' ? `${accounts.length} 个账号` : `${count} 个环境`}</span>
      {primaryJob && <span className="footer-progress">{primaryJob.label}{primaryProgress
        ? ` · ${primaryProgress.label}${primaryProgress.percent == null ? '' : ` ${primaryProgress.percent}%`}`
        : ` ${primaryJob.completed}/${primaryJob.total}`}</span>}
      <button className="queue-button" aria-expanded={jobsOpen} onClick={() => setJobsOpen(current => !current)}>
        <Clock3 size={15} />操作队列{outstanding.length > 0 && <span className="queue-count">{outstanding.length}</span>}{jobsOpen ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
      </button>
    </footer>
    {drawer && page === 'environments' && <EnvironmentDetails environment={drawer} data={data} onClose={() => setDrawerId(undefined)} readonly={readonly}
      onEdit={() => openDialog({ kind: 'environment', initial: drawer })} onFocus={handle => focus(drawer, handle)} onWindows={() => focus(drawer)} />}
    {jobsOpen && <JobsPanel jobs={data.jobs} onClose={() => setJobsOpen(false)} onCancel={id => {
      if (writable()) void api({ type: 'cancelJob', id }).then(refresh).catch(notifyError)
    }} />}
    {dialog && !readonly && <AppDialog dialog={dialog} data={data} onClose={() => setDialog(current => current === dialog ? undefined : current)} refresh={refresh} announce={announce} showJobs={showJobs} />}
    {notice && <div className={`toast ${notice.error ? 'toast-error' : ''}`} role={notice.error ? 'alert' : 'status'}>
      <span>{notice.text}</span><button type="button" className="icon-button" title="关闭提示" aria-label="关闭提示" onClick={() => setNotice(undefined)}><X size={16} /></button>
    </div>}
  </div>
}

function NavButton({ icon, label, count, active, onClick }: { icon: ReactNode; label: string; count?: number; active?: boolean; onClick: () => void }) {
  return <button className={`nav-button ${active ? 'nav-active' : ''}`} title={label} aria-label={label} aria-current={active ? 'page' : undefined} onClick={onClick}>
    <span className="nav-icon">{icon}</span><span className="nav-label">{label}</span>{count !== undefined && <span className="nav-count">{count}</span>}
  </button>
}
function Metric({ icon, label, count, variant, onClick }: { icon: ReactNode; label: string; count: number; variant?: string; onClick: () => void }) {
  return <button className={`metric ${variant || ''}`} onClick={onClick}><span className="metric-icon">{icon}</span><span className="metric-label">{label}</span><strong>{count}</strong></button>
}
function Menu({ title, label, children }: { title: string; label?: string; children: ReactNode }) {
  return <details className="menu-container" onKeyDown={event => { if (event.key === 'Escape') event.currentTarget.open = false }} onToggle={event => {
    const menu = event.currentTarget
    if (menu.open) {
      for (const other of document.querySelectorAll<HTMLDetailsElement>('details.menu-container[open]')) {
        if (other !== menu) other.open = false
      }
      const scrolling = menu.closest('.table-scroll')
      const body = menu.querySelector('.menu-body')
      if (scrolling && body) {
        const gap = scrolling.getBoundingClientRect().bottom - menu.getBoundingClientRect().bottom
        menu.dataset.side = gap < body.getBoundingClientRect().height + 7 ? 'above' : 'below'
      }
    }
  }}>
    <summary aria-label={title} title={title} className={`button compact ${label ? '' : 'menu-icon-button'}`}>{label || <Ellipsis size={18} />}{label && <ChevronDown size={14} />}</summary>
    <div className="menu-body" onClick={event => {
      if (event.target instanceof Element && event.target.closest('button')) (event.currentTarget.parentElement as HTMLDetailsElement).open = false
    }}>{children}</div>
  </details>
}

interface TableProps {
  rows: Environment[]
  groups: Map<string, Group>
  compact: boolean
  readonly: boolean
  selected: Set<string>
  drawerId?: string
  setSelected: (ids: Set<string>) => void
  openDetail: (id: string) => void
  openDialog: (dialog: DialogState) => void
  operate: (action: Action, ids: string[]) => void
  forceClose: (id: string) => Promise<void>
  focus: (item: Environment) => void
  closeEnvironment: (item: Environment) => void
  empty: ReactNode
}
function EnvironmentTable({ rows, groups, compact, readonly, selected, drawerId, setSelected, openDetail, openDialog, operate, forceClose, focus, closeEnvironment, empty }: TableProps) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const selectAll = useRef<HTMLInputElement>(null)
  const size = compact ? 46 : 56
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => size, overscan: 8 })
  const visibleSelected = rows.reduce((count, item) => count + Number(selected.has(item.id)), 0)
  useEffect(() => virtual.measure(), [size, virtual])
  useEffect(() => {
    if (selectAll.current) selectAll.current.indeterminate = visibleSelected > 0 && visibleSelected < rows.length
  }, [visibleSelected, rows.length])
  function toggleItem(id: string, checked: boolean) {
    const next = new Set(rows.filter(item => selected.has(item.id)).map(item => item.id))
    if (checked) next.add(id)
    else next.delete(id)
    setSelected(next)
  }
  return <div className={`table ${compact ? 'table-compact' : ''}`} role="table" aria-label="Chrome 环境" aria-rowcount={rows.length + 1}>
    <div className="table-header table-grid" role="row">
      <div role="columnheader"><input ref={selectAll} type="checkbox" aria-label="选择全部可见环境" disabled={!rows.length} checked={rows.length > 0 && visibleSelected === rows.length}
        onChange={event => setSelected(event.target.checked ? new Set(rows.map(item => item.id)) : new Set())} /></div>
      <div role="columnheader">环境名称</div><div role="columnheader" className="cell-account">账号</div><div role="columnheader" className="cell-group">分组</div>
      <div role="columnheader">状态</div><div role="columnheader" className="cell-windows">窗口</div><div role="columnheader" className="cell-time">最后使用</div><div role="columnheader" className="cell-actions">操作</div>
    </div>
    {rows.length === 0 ? empty : <div className="table-scroll" ref={scrollRef} role="rowgroup">
      <div className="table-virtual" style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(row => {
          const item = rows[row.index]
          const group = groups.get(item.groupId || '')
          const profileAccount = account(item)
          const pending = item.status === 'starting' || item.status === 'closing'
          const running = isActive(item.status)
          return <div role="row" aria-rowindex={row.index + 2} aria-selected={selected.has(item.id)} key={item.id}
            className={`table-row table-grid ${selected.has(item.id) ? 'row-selected' : ''} ${drawerId === item.id ? 'row-detail' : ''} `}
            style={{ minHeight: row.size, transform: `translateY(${row.start}px)` }}
            onDoubleClick={event => {
              if (event.target instanceof Element && event.target.closest('input, summary, .row-action, .menu-body')) return
              if (item.windows.length && !readonly) focus(item)
              else openDetail(item.id)
            }}>
            <div role="cell"><input type="checkbox" aria-label={`选择${item.name}`} checked={selected.has(item.id)} onChange={event => toggleItem(item.id, event.target.checked)} /></div>
            <div role="cell" className="cell-name">
              <button className="name-button" aria-label={item.name} title={item.userDataDir} onClick={() => openDetail(item.id)}>
                <span className="environment-symbol small"><AppWindow size={17} /></span><strong>{item.name}</strong>
              </button>
            </div>
            <div role="cell" className="cell-account" title={profileAccount || '未知'}>{profileAccount || <span className="muted">未知</span>}</div>
            <div role="cell" className="cell-group">{group ? <span className="group-label" style={{ '--group-color': group.color } as CSSProperties}><i />{group.name}</span> : <span className="muted">—</span>}</div>
            <div role="cell">{item.needsBinding ? <span className="status status-unknown" title="请编辑环境并重新绑定本机路径"><i />待绑定</span> : <StatusBadge status={item.status} />}</div>
            <div role="cell" className="cell-windows tabular">{item.windows.length}</div>
            <div role="cell" className="cell-time tabular">{formatDate(item.lastUsedAt)}</div>
            <div role="cell" className="cell-actions">
              <button className="icon-button row-action" disabled={readonly || pending} title={item.windows.length ? '定位窗口' : '启动环境'} aria-label={`${item.windows.length ? '定位' : '启动'}${item.name}`} onClick={() => item.windows.length ? focus(item) : operate('start', [item.id])}>{item.windows.length ? <AppWindow size={17} /> : <Play size={16} />}</button>
              <Menu title={`${item.name}的更多操作`}>
                <button onClick={() => openDetail(item.id)}><AppWindow size={16} />查看详情</button>
                <button disabled={readonly} onClick={() => openDialog({ kind: 'environment', initial: item })}><Settings2 size={16} />编辑环境</button>
                <button disabled={readonly || pending || !running} onClick={() => closeEnvironment(item)}><Square size={16} />正常关闭</button>
                <button disabled={readonly || pending || !running} className="danger-text" onClick={() => openDialog({
                  kind: 'confirm', title: '强制结束 Chrome 环境', description: `将强制结束「${item.name}」数据根目录下的 Chrome。相同目录中的其他 Profile 窗口也可能关闭，尚未保存的内容可能丢失。`, submit: '强制结束环境', danger: true, action: () => forceClose(item.id),
                })}><X size={16} />强制结束</button>
              </Menu>
            </div>
          </div>
        })}
      </div>
    </div>}
  </div>
}
