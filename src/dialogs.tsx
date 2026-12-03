import { useEffect, useMemo, useState, type FormEvent } from 'react'
import { AppWindow, Archive, Check, ChevronDown, ExternalLink, FolderInput, Folders, Grid2X2, HardDriveDownload, Layers, RefreshCw, ScanLine, Search, ShieldCheck, TriangleAlert, X } from 'lucide-react'
import { api, chooseFile, chooseZip, formatBytes, formatDate, isActive, jobLabels, readableError, type AppState, type BackupEstimate, type BackupMode, type BackupPreview, type Candidate, type EnvironmentDraft, type Group, type Profile } from './api'
import { EmptyMessage, Field, FormFooter, InfoBox, Modal, PathControl, SnapshotEntry, StatusBadge } from './components'

export type DialogState =
  | { kind: 'environment'; initial?: Partial<EnvironmentDraft> }
  | { kind: 'group'; group?: Group }
  | { kind: 'scan' }
  | { kind: 'move' | 'arrange'; ids: string[] }
  | { kind: 'windows'; id: string }
  | { kind: 'snapshots'; restore?: boolean }
  | { kind: 'exportConfig' }
  | { kind: 'exportData'; ids?: string[]; mode?: BackupMode }
  | { kind: 'restoreBackup' }
  | { kind: 'confirm'; title: string; description: string; submit: string; action: () => Promise<void>; danger?: boolean }

interface DialogProps {
  dialog: DialogState
  data: AppState
  onClose: () => void
  refresh: () => Promise<void>
  announce: (text: string) => void
  showJobs: () => void
}
type Common = Pick<DialogProps, 'onClose' | 'data' | 'refresh' | 'announce' | 'showJobs'>

function useTask(onClose: () => void, announce: (text: string) => void) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function run(action: () => Promise<void>, success?: string) {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await action()
      if (success) { announce(success); onClose() }
    } catch (caught) {
      setError(readableError(caught))
    } finally { setBusy(false) }
  }
  return { busy, error, run, setError }
}

function ErrorText({ children }: { children?: string }) {
  return children ? <InfoBox error>{children}</InfoBox> : null
}

function modalForm(action: () => void) {
  return (event: FormEvent) => { event.preventDefault(); action() }
}

export function AppDialog(props: DialogProps) {
  const { dialog } = props
  switch (dialog.kind) {
    case 'environment': return <EnvironmentDialog {...props} initial={dialog.initial} />
    case 'group': return <GroupDialog {...props} group={dialog.group} />
    case 'scan': return <ScanDialog {...props} />
    case 'move': return <MoveDialog {...props} ids={dialog.ids} />
    case 'arrange': return <ArrangeDialog {...props} ids={dialog.ids} />
    case 'windows': return <WindowsDialog {...props} id={dialog.id} />
    case 'snapshots': return <SnapshotsDialog {...props} restore={dialog.restore} />
    case 'exportConfig': return <ExportDialog {...props} ids={[]} />
    case 'exportData': return <ExportDialog {...props} ids={dialog.ids} mode={dialog.mode ?? 'full'} />
    case 'restoreBackup': return <RestoreDialog {...props} />
    case 'confirm': return <ConfirmDialog {...props} {...dialog} />
  }
}

function EnvironmentDialog({ initial, data, onClose, refresh, announce }: Common & { initial?: Partial<EnvironmentDraft> }) {
  const [name, setName] = useState(initial?.name || '')
  const [chrome, setChrome] = useState(initial?.chromeExePath || data.chromePath || '')
  const [directory, setDirectory] = useState(initial?.userDataDir || '')
  const [profile, setProfile] = useState(initial?.launchProfileDir || '')
  const [group, setGroup] = useState(initial?.groupId || '')
  const [account, setAccount] = useState(initial?.manualAccountLabel || '')
  const [create, setCreate] = useState(false)
  const [leaf, setLeaf] = useState('')
  const task = useTask(onClose, announce)
  const environment = data.environments.find(item => item.id === initial?.id)
  function submit() {
    if (create && !validLeaf(leaf.trim())) { task.setError('请输入不含路径分隔符的有效 Windows 文件夹名称。'); return }
    void task.run(async () => {
      await api({ type: 'saveEnvironment', environment: {
        id: initial?.id, name: name.trim(), chromeExePath: chrome.trim(), userDataDir: create ? joinWindows(directory, leaf.trim()) : directory.trim(),
        launchProfileDir: profile.trim() || null, groupId: group || null, manualAccountLabel: account.trim() || null, createDirectory: create,
      } })
      await refresh()
    }, initial?.id ? '环境已更新' : '环境已添加')
  }
  return <Modal title={initial?.id ? '编辑环境' : '添加环境'} description="绑定 Chrome 程序与独立的用户数据目录。" icon={<AppWindow size={20} />} onClose={onClose}>
    <form className="form" onSubmit={modalForm(submit)}>
      {!initial?.id && !initial?.userDataDir && <div className="segments">
        <button type="button" aria-pressed={!create} onClick={() => { setCreate(false); setDirectory('') }}>接入现有目录</button>
        <button type="button" aria-pressed={create} onClick={() => { setCreate(true); setDirectory('') }}>新建数据目录</button>
      </div>}
      <Field label="环境名称"><input autoFocus required maxLength={100} value={name} placeholder="例如 资料研究" onChange={event => setName(event.target.value)} /></Field>
      <PathControl label="Chrome 程序" value={chrome} onChange={setChrome} placeholder="选择 chrome.exe" onChoose={() => void task.run(async () => { const path = await chooseFile('chrome'); if (path) setChrome(path) })} />
      <PathControl label={create ? '新目录的上一级文件夹' : '用户数据根目录'} value={directory} onChange={setDirectory} placeholder={create ? '选择一个上级文件夹' : '选择包含 Local State 的目录'} onChoose={() => void task.run(async () => { const path = await chooseFile('directory'); if (path) setDirectory(path) })} />
      {create && <Field label="新文件夹名称"><input required value={leaf} onChange={event => setLeaf(event.target.value)} placeholder="例如 research" /></Field>}
      <div className="form-grid">
        <Field label="启动 Profile" hint="留空使用 Chrome 的默认选择。">
          <input list="profile-options" value={profile} placeholder="例如 Profile 1" onChange={event => setProfile(event.target.value)} />
          <datalist id="profile-options">{environment?.profiles.map(item => <option key={item.directory} value={item.directory}>{item.name}</option>)}</datalist>
        </Field>
        <Field label="分组"><select value={group} onChange={event => setGroup(event.target.value)}>
          <option value="">未分组</option>{data.groups.map(item => <option value={item.id} key={item.id}>{item.name}</option>)}
        </select></Field>
      </div>
      <Field label="账号备注" hint="填写后优先显示此备注。"><input value={account} maxLength={160} onChange={event => setAccount(event.target.value)} placeholder="用于识别账号的名称" /></Field>
      <ErrorText>{task.error}</ErrorText>
      <FormFooter onClose={onClose} busy={task.busy} submit={initial?.id ? '保存环境' : '添加环境'} />
    </form>
  </Modal>
}

const colors = [
  ['靛蓝', '#6672d9'], ['青绿', '#369675'], ['金棕', '#ca824a'], ['莓红', '#c2637e'],
  ['湖蓝', '#3c91bf'], ['紫罗兰', '#9771c8'], ['苔绿', '#7f9740'], ['石板灰', '#778399'],
]
function GroupDialog({ group, onClose, refresh, announce }: Common & { group?: Group }) {
  const [name, setName] = useState(group?.name || '')
  const [color, setColor] = useState(group?.color || colors[0][1])
  const task = useTask(onClose, announce)
  return <Modal title={group ? '编辑分组' : '新建分组'} icon={<Folders size={20} />} onClose={onClose}>
    <form className="form" onSubmit={modalForm(() => void task.run(async () => {
      await api({ type: 'saveGroup', group: { id: group?.id, name: name.trim(), color } }); await refresh()
    }, group ? '分组已更新' : '分组已创建'))}>
      <Field label="分组名称"><input autoFocus required maxLength={60} value={name} onChange={event => setName(event.target.value)} placeholder="例如 项目协作" /></Field>
      <div className="field"><span>分组颜色</span><div className="colors">
        {colors.map(([label, value]) => <button type="button" title={label} aria-label={label} aria-pressed={color === value} key={value} style={{ backgroundColor: value }} onClick={() => setColor(value)}>{color === value && <Check size={16} />}</button>)}
      </div></div>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} submit={group ? '保存分组' : '创建分组'} />
    </form>
  </Modal>
}

function ScanDialog({ data, onClose, refresh, announce, showJobs }: Common) {
  const [results, setResults] = useState<{ candidates: Candidate[]; unknown: number }>()
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [expanded, setExpanded] = useState<Set<string>>(new Set())
  const [query, setQuery] = useState('')
  const [launch, setLaunch] = useState<{ name: string; jobId?: string; message?: string }>()
  const task = useTask(onClose, announce)
  useEffect(() => {
    let active = true
    api<{ candidates: Candidate[]; unknown: number }>({ type: 'scan' }).then(result => {
      if (!active) return
      const known = new Set(data.environments.map(item => pathKey(item.userDataDir)))
      setSelected(new Set(result.candidates.filter(item => !item.registered && !known.has(pathKey(item.userDataDir))).map(item => item.userDataDir)))
      const firstWithProfiles = result.candidates.find(item => item.profiles?.length)
      if (firstWithProfiles) setExpanded(new Set([firstWithProfiles.userDataDir]))
      setResults(result)
    }).catch(error => { if (active) task.setError(readableError(error)) })
    return () => { active = false }
    // Each opened scan stays attached to a single discovery request.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const known = new Set(data.environments.map(item => pathKey(item.userDataDir)))
  const registered = (item: Candidate) => item.registered || known.has(pathKey(item.userDataDir))
  const pending = results?.candidates.filter(item => selected.has(item.userDataDir) && !registered(item)) || []
  const needle = query.trim().toLocaleLowerCase()
  const visible = (results?.candidates || []).flatMap(candidate => {
    const profiles = candidate.profiles || []
    const rootMatch = !needle || [candidate.name, candidate.userDataDir].some(value => value.toLocaleLowerCase().includes(needle))
    const matches = rootMatch ? profiles : profiles.filter(profile => [profile.name, profile.email, profile.directory].some(value => value?.toLocaleLowerCase().includes(needle)))
    return rootMatch || matches.length ? [{ candidate, profiles: matches }] : []
  })
  const totalProfiles = results?.candidates.reduce((sum, candidate) => sum + (candidate.profiles?.length || 0), 0) || 0
  const matchingProfiles = visible.reduce((sum, item) => sum + item.profiles.length, 0)
  const launchJob = data.jobs.find(job => job.id === launch?.jobId)
  const activeLaunch = Boolean(launchJob && ['queued', 'running', 'pending'].includes(launchJob.state))
  function importResults() {
    void task.run(async () => {
      const errors: string[] = []
      const saved = new Set<string>()
      for (const item of pending) {
        try {
          await api({ type: 'saveEnvironment', environment: { name: item.name, chromeExePath: item.chromeExePath, userDataDir: item.userDataDir, launchProfileDir: item.launchProfileDir } })
          saved.add(item.userDataDir)
        } catch (error) { errors.push(`${item.name}：${readableError(error)}`) }
      }
      setSelected(current => new Set([...current].filter(path => !saved.has(path))))
      await refresh()
      if (saved.size) announce(`已添加 ${saved.size} 个环境`)
      if (errors.length) throw new Error(errors.join('\n'))
      onClose()
    })
  }
  function openProfile(candidate: Candidate, profile: Profile) {
    setLaunch(undefined)
    void task.run(async () => {
      const outcome = await api({ type: 'openProfile', chromeExePath: candidate.chromeExePath, userDataDir: candidate.userDataDir, profileDirectory: profile.directory })
      setLaunch({ name: profile.name || profile.directory, jobId: outcome?.jobId, message: outcome?.message })
      await refresh()
      if (outcome?.jobId) showJobs()
    })
  }
  return <Modal title="扫描 Chrome 与 Profile" description="按名称、账号或目录查找 Profile。打开 Profile 与登记环境可分别操作。" icon={<ScanLine size={21} />} onClose={onClose} wide>
    <form className="form" onSubmit={modalForm(importResults)}>
      {!results && !task.error && <div className="inline-loading"><RefreshCw className="spin" size={18} />正在查找 Chrome 数据目录与 Profile…</div>}
      {results && results.candidates.length === 0 && <EmptyMessage icon={<ScanLine size={25} />} title="未找到 Chrome 数据目录" description="可打开目标 Chrome 后重新扫描，或手动选择已有的用户数据根目录。" />}
      {results && results.candidates.length > 0 && <>
        <label className="search profile-search"><Search size={17} /><input autoFocus aria-label="搜索 Chrome Profile" placeholder="搜索 Profile 名称、账号或目录" value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') event.preventDefault() }} />
          {query && <button type="button" className="icon-button" title="清空 Profile 搜索" aria-label="清空 Profile 搜索" onClick={() => setQuery('')}><X size={15} /></button>}
        </label>
        <div className="form-list-heading"><strong>{visible.length} 个数据目录 <span>{needle ? `${matchingProfiles} / ${totalProfiles}` : totalProfiles} 个 Profile</span></strong></div>
        {visible.length ? <div className="check-list scan-results">
          {visible.map(({ candidate: item, profiles }) => {
            const alreadyAdded = registered(item)
            const showProfiles = Boolean(needle) || expanded.has(item.userDataDir)
            return <section className="scan-root" key={item.userDataDir}>
              <div className="check-entry">
                <input type="checkbox" aria-label={`登记 ${item.name}`} disabled={alreadyAdded || task.busy || activeLaunch} checked={alreadyAdded || selected.has(item.userDataDir)} onChange={event => setSelected(current => toggle(current, item.userDataDir, event.target.checked))} />
                <span className="entry-copy"><strong>{item.name}</strong><span title={item.userDataDir}>{item.userDataDir}</span></span>
                {alreadyAdded && <span className="tag">已登记</span>}
                <span className="tag">{item.windowCount} 个窗口</span>
                {profiles.length > 0 && <button type="button" className="button compact scan-profiles-toggle" aria-expanded={showProfiles} disabled={Boolean(needle)} onClick={() => setExpanded(current => toggle(current, item.userDataDir, !showProfiles))}>
                  {profiles.length} 个 Profile <ChevronDown size={14} />
                </button>}
              </div>
              {showProfiles && profiles.length > 0 && <ul className="scan-profiles" aria-label={`${item.name}的 Profile`}>
                {profiles.map(profile => <li className="scan-profile" key={profile.directory}>
                  <span className="profile-initial" aria-hidden="true">{(profile.name || profile.directory).slice(0, 1).toUpperCase()}</span>
                  <span className="entry-copy"><strong>{profile.name || profile.directory}</strong><span title={[profile.directory, profile.email].filter(Boolean).join(' · ')}>{profile.directory}{profile.email ? ` · ${profile.email}` : ''}</span></span>
                  <button type="button" className="button compact" aria-label={`打开 ${profile.name || profile.directory}`} disabled={task.busy || activeLaunch} onClick={() => openProfile(item, profile)}><ExternalLink size={14} />打开</button>
                </li>)}
              </ul>}
            </section>
          })}
        </div> : <EmptyMessage icon={<Search size={23} />} title="没有匹配的 Profile" description="试试 Profile 名称、账号邮箱，或 Default、Profile 1 等目录名。" />}
        {!!pending.length && needle && <InfoBox>仍有 {pending.length} 个勾选的数据根目录待登记。搜索只影响显示。</InfoBox>}
      </>}
      {!!results?.unknown && <InfoBox>有 {results.unknown} 个 Chrome 进程的归属待确认，可手动添加对应的数据目录。</InfoBox>}
      {launch && <InfoBox error={launchJob?.state === 'failed'}><span role="status">「{launch.name}」{launchJob ? (launchJob.items[0]?.message || jobLabels[launchJob.state] || launchJob.state) : launch.message || '已提交打开请求'}</span></InfoBox>}
      <ErrorText>{task.error}</ErrorText>
      <FormFooter onClose={onClose} busy={task.busy} disabled={!pending.length || activeLaunch} submit={`添加选中环境 (${pending.length})`} />
    </form>
  </Modal>
}

function pathKey(path: string) { return path.replace(/^\\\\\?\\/, '').replace(/[/\\]+$/, '').toLowerCase() }
function toggle<T>(current: Set<T>, value: T, checked: boolean) {
  const result = new Set(current)
  if (checked) result.add(value)
  else result.delete(value)
  return result
}

function MoveDialog({ ids, data, onClose, refresh, announce }: Common & { ids: string[] }) {
  const [groupId, setGroupId] = useState('')
  const task = useTask(onClose, announce)
  return <Modal title="移动到分组" description={`将选中的 ${ids.length} 个环境移动到同一分组。`} icon={<FolderInput size={20} />} onClose={onClose}>
    <form className="form" onSubmit={modalForm(() => void task.run(async () => {
      await api({ type: 'moveEnvironments', ids, groupId: groupId || null }); await refresh()
    }, `已更新 ${ids.length} 个环境的分组`))}>
      <Field label="目标分组"><select autoFocus value={groupId} onChange={event => setGroupId(event.target.value)}>
        <option value="">未分组</option>{data.groups.map(item => <option value={item.id} key={item.id}>{item.name}</option>)}
      </select></Field>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} submit="移动环境" />
    </form>
  </Modal>
}

function ArrangeDialog({ ids, data, onClose, refresh, announce, showJobs }: Common & { ids: string[] }) {
  const [rows, setRows] = useState(data.settings.defaultRows)
  const [columns, setColumns] = useState(data.settings.defaultColumns)
  const [monitorId, setMonitor] = useState('')
  const task = useTask(onClose, announce)
  const count = data.environments.filter(item => ids.includes(item.id)).reduce((total, item) => total + item.windows.length, 0)
  return <Modal title="排列窗口" description={`已选 ${ids.length} 个环境，当前有 ${count} 个可见窗口。`} icon={<Grid2X2 size={20} />} onClose={onClose}>
    <form className="form" onSubmit={modalForm(() => void task.run(async () => {
      const outcome = await api({ type: 'arrange', ids, rows, columns, monitorId: monitorId || undefined })
      await refresh()
      if (outcome?.jobId) showJobs()
    }, '已提交窗口排列'))}>
      <Field label="显示器"><select value={monitorId} onChange={event => setMonitor(event.target.value)}>
        <option value="">自动选择</option>{data.monitors.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
      </select></Field>
      <div className="layout-options">{[[1, 2, '两列'], [2, 2, '四宫格'], [2, 3, '六宫格']].map(([r, c, label]) =>
        <button key={label} type="button" className="layout-choice" aria-pressed={rows === r && columns === c} onClick={() => { setRows(Number(r)); setColumns(Number(c)) }}>
          <span className="mini-grid" style={{ gridTemplateColumns: `repeat(${c},1fr)`, gridTemplateRows: `repeat(${r},1fr)` }}>
            {Array.from({ length: Number(r) * Number(c) }, (_, i) => <i key={i} />)}
          </span>{label}
        </button>)}</div>
      <div className="form-grid">
        <Field label="行数"><input type="number" min={1} max={12} required value={Number.isNaN(rows) ? '' : rows} onChange={event => setRows(event.target.valueAsNumber)} /></Field>
        <Field label="列数"><input type="number" min={1} max={12} required value={Number.isNaN(columns) ? '' : columns} onChange={event => setColumns(event.target.valueAsNumber)} /></Field>
      </div>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} disabled={count === 0} submit="排列窗口" />
    </form>
  </Modal>
}

function WindowsDialog({ id, data, onClose, refresh, announce, showJobs }: Common & { id: string }) {
  const env = data.environments.find(item => item.id === id)
  const task = useTask(onClose, announce)
  return <Modal title={env ? `${env.name}的窗口` : 'Chrome 窗口'} description="选择要定位的窗口。" icon={<AppWindow size={20} />} onClose={onClose}>
    <div className="form">
      <div className="check-list">{env?.windows.map((item, index) => <button type="button" className="select-entry" key={item.handle} disabled={task.busy} onClick={() => void task.run(async () => {
        const outcome = await api({ type: 'operate', action: 'focus', ids: [id], windowHandle: item.handle })
        await refresh()
        if (outcome?.jobId) showJobs()
      }, '已提交定位请求')}><AppWindow size={18} /><span>{item.title || `Chrome 窗口 ${index + 1}`}</span></button>)}</div>
      {(!env || !env.windows.length) && <InfoBox>这个环境目前没有可定位的窗口。</InfoBox>}
      <ErrorText>{task.error}</ErrorText>
    </div>
  </Modal>
}

function SnapshotsDialog({ restore, data, onClose, refresh, announce, showJobs }: Common & { restore?: boolean }) {
  const [name, setName] = useState('')
  const task = useTask(onClose, announce)
  return <Modal title={restore ? '恢复工作区' : '保存工作区'} description={restore ? '选择一个快照，重新打开环境并恢复可匹配的窗口位置。' : '将当前运行环境和窗口布局保存为快照。'} icon={<Layers size={20} />} onClose={onClose} wide={restore}>
    {restore ? <div className="form">
      {data.snapshots.length > 0
        ? <div className="check-list">{data.snapshots.map(item => <SnapshotEntry key={item.id} title={item.name} createdAt={item.createdAt} environmentCount={item.environmentCount} action={<button className="button compact" disabled={task.busy} onClick={() => void task.run(async () => {
          const outcome = await api({ type: 'restoreSnapshot', id: item.id }); await refresh()
          if (outcome?.jobId) showJobs()
        }, '已提交工作区恢复')}>恢复</button>} />)}</div>
        : <EmptyMessage icon={<Layers size={24} />} title="还没有工作区快照" description="打开要保存的 Chrome 环境后，在工作区页面保存快照。" />}
      <ErrorText>{task.error}</ErrorText>
    </div> : <form className="form" onSubmit={modalForm(() => void task.run(async () => {
      await api({ type: 'saveSnapshot', name: name.trim() }); await refresh()
    }, '工作区已保存'))}>
      <Field label="快照名称"><input autoFocus required value={name} maxLength={100} onChange={event => setName(event.target.value)} placeholder="例如 周一工作区" /></Field>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} submit="保存快照" />
    </form>}
  </Modal>
}

function ConfirmDialog({ title, description, submit, action, danger, onClose, announce }: Common & {
  title: string; description: string; submit: string; action: () => Promise<void>; danger?: boolean
}) {
  const task = useTask(onClose, announce)
  return <Modal title={title} description={description} icon={danger ? <TriangleAlert size={20} /> : <ShieldCheck size={20} />} onClose={onClose}>
    <form className="form" onSubmit={modalForm(() => void task.run(async () => { await action(); onClose() }))}>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} submit={submit} danger={danger} />
    </form>
  </Modal>
}

function ExportDialog({ ids, mode, data, onClose, refresh, announce, showJobs }: Common & { ids?: string[]; mode?: BackupMode }) {
  const hasData = mode != null
  const compact = mode === 'compact'
  const targets = data.backupTargets ?? data.environments.map(item => ({
    id: item.id, name: item.name, userDataDir: item.userDataDir, profileCount: item.profiles.length, windowCount: item.windows.length,
    status: isActive(item.status) ? 'running' as const : item.status === 'stopped' ? 'stopped' as const : 'unknown' as const,
    registered: true,
  }))
  const [selected, setSelected] = useState(() => new Set(ids || targets.map(item => item.id)))
  const [path, setPath] = useState('')
  const [password, setPassword] = useState('')
  const [verify, setVerify] = useState('')
  const [closeRunning, setCloseRunning] = useState(false)
  const [reopen, setReopen] = useState(false)
  const [estimate, setEstimate] = useState<BackupEstimate>()
  const [estimateError, setEstimateError] = useState('')
  const [estimating, setEstimating] = useState(() => Boolean(mode && selected.size))
  const [destinationSpace, setDestinationSpace] = useState<{ path: string; availableBytes: number | null }>()
  const task = useTask(onClose, announce)
  useEffect(() => {
    if (!mode || !selected.size) { setEstimate(undefined); setEstimating(false); return }
    let current = true
    setEstimate(undefined)
    setEstimateError('')
    setEstimating(true)
    const timeout = window.setTimeout(() => {
      api<BackupEstimate>({ type: 'estimateBackup', ids: [...selected], mode }).then(result => {
        if (current) setEstimate(result)
      }).catch(error => { if (current) setEstimateError(readableError(error)) }).finally(() => { if (current) setEstimating(false) })
    }, 300)
    return () => { current = false; window.clearTimeout(timeout) }
  }, [mode, selected])
  useEffect(() => {
    if (!hasData || !path) return
    let current = true
    api<{ availableBytes: number | null }>({ type: 'backupDestinationSpace', path }).then(({ availableBytes }) => {
      if (current) setDestinationSpace({ path, availableBytes })
    }).catch(() => { if (current) setDestinationSpace({ path, availableBytes: null }) })
    return () => { current = false }
  }, [hasData, path])
  const chosen = targets.filter(item => selected.has(item.id))
  const profileCount = chosen.reduce((total, item) => total + item.profileCount, 0)
  const active = chosen.filter(item => item.status === 'running' || estimate?.runningIds?.includes(item.id))
  const running = chosen.some(item => item.status === 'running')
  const unknown = chosen.some(item => item.status === 'unknown')
  const missing = chosen.length < selected.size
  const allSelected = targets.length > 0 && chosen.length === targets.length && !missing
  const availableBytes = destinationSpace?.path === path ? destinationSpace.availableBytes : null
  const blocked = !path || (hasData && (!chosen.length || missing || (running && !closeRunning)))
  function applySelection(next: Set<string>) {
    setSelected(next)
    setCloseRunning(false)
    setReopen(false)
  }
  function submit() {
    if (blocked) return
    if (password !== verify) { task.setError('两次输入的密码不同。'); return }
    const allowClose = hasData && active.length > 0 && closeRunning
    void task.run(async () => {
      const outcome = await api({
        type: 'exportBackup', path, password: password || undefined, ids: hasData ? [...selected] : undefined, mode,
        closeRunning: allowClose, reopen: allowClose && reopen,
      })
      await refresh()
      if (outcome?.jobId) showJobs()
    }, '已提交备份任务')
  }
  return <Modal title={compact ? '精简备份 Chrome 数据' : hasData ? '备份完整 Chrome 数据' : '仅导出管理配置'} description={hasData ? '把选中的 Chrome 数据目录及其中所有 Profile 保存为加密 ZIP。' : '此 ZIP 仅保存 MultiChrome 的环境绑定、分组、备注、设置和工作区。'} icon={<Archive size={20} />} onClose={onClose} wide={hasData}>
    <form className="form" onSubmit={modalForm(submit)}>
      {hasData && <>
        {compact && <InfoBox>跳过 <code>Cache</code>、<code>Code Cache</code> 和 <code>GPUCache</code> 等可重建缓存。保留书签、历史、扩展、会话及站点离线数据，Chrome 原文件保留在原位置。</InfoBox>}
        <div className="form-list-heading"><strong>备份范围 <span>{chosen.length} / {targets.length} 个数据目录，{profileCount} 个 Profile</span></strong>
          {targets.length > 0 && <button className="text-button" type="button" onClick={() => applySelection(allSelected ? new Set() : new Set(targets.map(item => item.id)))}>{allSelected ? '取消全选' : '全选'}</button>}</div>
        <div className="check-list export-list">
          {targets.map(item => <label key={item.id} className="check-entry">
            <input type="checkbox" checked={selected.has(item.id)} aria-label={`备份 ${item.name}`} onChange={event => applySelection(toggle(selected, item.id, event.target.checked))} />
            <span className="entry-copy"><strong>{item.name}</strong><span title={item.userDataDir}>{item.userDataDir}</span></span>
            <span className="tag">{item.registered ? '已登记' : '自动发现'} · {item.profileCount} 个 Profile</span>
            <StatusBadge status={item.status} />
          </label>)}
          {!targets.length && <InfoBox>未发现可备份的 Chrome 数据目录。可先在环境管理中添加自定义目录。</InfoBox>}
        </div>
        {missing && <InfoBox error>部分已选目录当前不可用，请重新选择备份范围。</InfoBox>}
        {!!chosen.length && !missing && <InfoBox>
          <span>{estimating ? '正在估算待打包数据量…' : estimate ? `待打包数据约 ${formatBytes(estimate.bytes)}（压缩前）` : '暂时无法估算数据量，提交后将检查可用空间。'}</span>
          {availableBytes != null && <span>目标磁盘可用 {formatBytes(availableBytes)}</span>}
          {estimateError && <small>{estimateError}</small>}
        </InfoBox>}
        {active.length > 0 && <InfoBox><strong>{running ? '备份前需要退出正在运行的 Chrome' : '估算时检测到 Chrome 正在使用所选目录'}</strong><span>{active.map(item => item.name).join('、')}</span>
          <span>可以自行退出 Chrome，也可以在下面授权关闭。开始备份时会重新检查占用状态。所选目录中其他账号的 Chrome 窗口也可能关闭。</span>
          <label className="checkbox-label"><input type="checkbox" checked={closeRunning} onChange={event => {
            setCloseRunning(event.target.checked)
            if (!event.target.checked) setReopen(false)
          }} />允许 MultiChrome 在备份前正常关闭所选目录中的 Chrome</label>
          {closeRunning && <label className="checkbox-label"><input type="checkbox" checked={reopen} onChange={event => setReopen(event.target.checked)} />备份完成后重新打开本次关闭的 Chrome 环境</label>}
        </InfoBox>}
        {unknown && <InfoBox>部分目录的运行状态待确认。提交后，MultiChrome 会核对占用状态，再开始备份。</InfoBox>}
      </>}
      {!hasData && <InfoBox><code>config.json</code> 保存管理设置。需要浏览器资料时，请选择精简备份或完整备份。</InfoBox>}
      <PathControl label="保存位置" value={path} placeholder="选择 ZIP 保存位置" onChoose={() => void task.run(async () => {
        const choice = await chooseZip(compact ? 'MultiChrome-compact-chrome-data.zip' : hasData ? 'MultiChrome-complete-chrome-data.zip' : 'MultiChrome-settings-only.zip')
        if (choice) setPath(choice)
      })} />
      <div className="form-grid">
        <Field label={hasData ? '备份密码' : '备份密码（可选）'}><input type="password" required={hasData} autoComplete="new-password" value={password} onChange={event => setPassword(event.target.value)} /></Field>
        <Field label="确认密码"><input type="password" required={hasData || !!password} autoComplete="new-password" value={verify} onChange={event => setVerify(event.target.value)} /></Field>
      </div>
      <ErrorText>{task.error}</ErrorText><FormFooter onClose={onClose} busy={task.busy} disabled={blocked} submit={compact ? '开始精简备份' : hasData ? '开始完整备份' : '导出管理配置'} />
    </form>
  </Modal>
}

function validLeaf(leaf: string) {
  return leaf.length > 0 && !/[<>:"/\\|?*\x00-\x1f]/.test(leaf) && !/[. ]$/.test(leaf) && !/^(con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(leaf)
}
function safeLeaf(name: string) {
  return (name.replace(/[<>:"/\\|?*\x00-\x1f]/g, '-').replace(/[. ]+$/, '').trim().slice(0, 55) || 'MultiChrome') + '-restored'
}
function joinWindows(parent: string, leaf: string) { return parent.replace(/[/\\]+$/, '') + '\\' + leaf }

function RestoreDialog({ onClose, refresh, announce, showJobs }: Common) {
  const [path, setPath] = useState('')
  const [password, setPassword] = useState('')
  const [preview, setPreview] = useState<BackupPreview>()
  const [parents, setParents] = useState<Record<string, string>>({})
  const [leaves, setLeaves] = useState<Record<string, string>>({})
  const [selected, setSelected] = useState(new Set<string>())
  const [importConfig, setImportConfig] = useState(true)
  const task = useTask(onClose, announce)
  const destinations = useMemo(() => [...selected].map(id => ({ id, path: parents[id] && validLeaf(leaves[id]?.trim() || '') ? joinWindows(parents[id], leaves[id].trim()) : '' })), [selected, parents, leaves])
  const hasData = preview?.kind === 'full' || preview?.kind === 'compact'
  function inspect() {
    void task.run(async () => {
      const result = await api<BackupPreview>({ type: 'inspectBackup', path, password: password || undefined })
      setPreview(result)
      setParents({})
      setLeaves(Object.fromEntries(result.environments.map((item, index) => [item.id, `${safeLeaf(item.name)}-${index + 1}`])))
      setSelected(new Set(result.environments.map(item => item.id)))
      setImportConfig(true)
    })
  }
  function restore() {
    void task.run(async () => {
      const choices = hasData ? destinations : []
      if (choices.some(item => !item.path)) throw new Error('请为每个选中的环境指定新目录。')
      if (new Set(choices.map(item => pathKey(item.path))).size !== choices.length) throw new Error('每个环境需要不同的目标目录。')
      const outcome = await api({ type: 'restoreBackup', path, password: password || undefined, importConfig, destinations: choices })
      await refresh()
      if (outcome?.jobId) showJobs()
    }, '已提交恢复任务')
  }
  return <Modal title="从 ZIP 恢复" description={preview ? '确认预览内容和目标目录，再应用恢复。' : '先校验备份的格式、密码和清单，再预览将恢复的内容。'} icon={<HardDriveDownload size={21} />} onClose={onClose} wide>
    <form className="form" onSubmit={modalForm(preview ? restore : inspect)}>
      {!preview ? <>
        <PathControl label="备份文件" value={path} placeholder="选择 ZIP 备份" onChoose={() => void task.run(async () => { const choice = await chooseFile('zip'); if (choice) setPath(choice) })} />
        <Field label="备份密码（按需填写）"><input type="password" autoComplete="off" value={password} onChange={event => setPassword(event.target.value)} /></Field>
        {task.busy && <InfoBox>正在验证备份文件。校验完成后才能预览和导入。</InfoBox>}
      </> : <>
        <div className="restore-summary"><ShieldCheck size={23} /><div className="entry-copy"><strong>{preview.kind === 'compact' ? '精简 Chrome 数据备份' : hasData ? '完整 Chrome 数据备份' : '管理配置备份'}{preview.version == null ? '' : ` · 版本 ${preview.version}`}</strong>
          <span>{formatDate(preview.createdAt)} · {preview.configCount} 个环境 · {preview.groupCount} 个分组{preview.encrypted ? ' · 已加密' : ''}</span></div>
          <button type="button" className="button compact" onClick={() => setPreview(undefined)} disabled={task.busy}><X size={14} />更换备份</button></div>
        {hasData && preview.environments.length > 0 && <div className="check-list restore-list">{preview.environments.map(item =>
          <div key={item.id} className="restore-entry">
            <label className="check-entry">
              <input type="checkbox" checked={selected.has(item.id)} onChange={event => setSelected(current => toggle(current, item.id, event.target.checked))} />
              <span className="entry-copy"><strong>{item.name}</strong><span>{item.pathStatus || item.userDataDir}</span></span>
              <span className="tag">{formatBytes(item.bytes)}</span>
            </label>
            {selected.has(item.id) && <div className="restore-destination">
              <PathControl label="目标上级文件夹" value={parents[item.id] || ''} placeholder="选择上级文件夹" required={false} onChoose={() => void task.run(async () => {
                const choice = await chooseFile('directory')
                if (choice) setParents(current => ({ ...current, [item.id]: choice }))
              })} />
              <Field label="新文件夹名称"><input required value={leaves[item.id] || ''} onChange={event => setLeaves(current => ({ ...current, [item.id]: event.target.value }))} /></Field>
            </div>}
          </div>)}</div>}
        {(preview.configuration?.length || preview.groups?.length) ? <details className="preview-configuration" open={!hasData}>
          <summary>配置明细与路径状态</summary>
          <div className="check-list">
            {preview.configuration?.map(item => <div className="check-entry" key={item.id}>
              <span className="entry-copy"><strong>{item.name}</strong><span title={item.userDataDir}>{item.userDataDir}</span></span>
              {item.pathStatus && <span className="tag">{item.pathStatus}</span>}
            </div>)}
            {preview.groups?.map(item => <div className="check-entry" key={`group-${item.id}`}><span className="group-dot" style={{ backgroundColor: item.color }} /><span>分组 · {item.name}</span></div>)}
          </div>
          {preview.configuration?.some(item => item.pathStatus?.includes('其他环境登记')) && <InfoBox>有数据目录已被本机其他环境登记。请核对现有绑定，必要时先移除旧管理项或在恢复后重新绑定。</InfoBox>}
        </details> : null}
        {hasData && <label className="checkbox-label"><input type="checkbox" checked={importConfig} onChange={event => setImportConfig(event.target.checked)} />同时导入管理配置并绑定已恢复的数据目录</label>}
        <InfoBox>{hasData ? '恢复使用新目录。换电脑或重装 Windows 后，某些网站可能需要重新登录。' : '导入后可在环境详情中重新绑定本机路径，也可在备份与恢复页面回退导入的配置。'}</InfoBox>
      </>}
      <ErrorText>{task.error}</ErrorText>
      <FormFooter onClose={onClose} busy={task.busy}
        disabled={!path || (hasData && (destinations.some(item => !item.path) || (!destinations.length && !importConfig)))}
        submit={preview ? '确认恢复' : '验证并预览'} />
    </form>
  </Modal>
}
