import { useEffect, useState, type ReactNode } from 'react'
import { AppWindow, Archive, Clock3, Ellipsis, ExternalLink, FileArchive, HardDriveDownload, Layers, Monitor, Moon, PanelTop, Settings2, Sun, X } from 'lucide-react'
import { account, backupProgress, formatDate, jobLabels, readableError, type AppState, type Environment, type Job, type Settings, type Theme } from './api'
import { EmptyMessage, Field, InfoBox, SettingsEntry, SnapshotEntry, StatusBadge } from './components'
import { type DialogState } from './dialogs'

export function EnvironmentDetails({ environment, data, onClose, onEdit, onFocus, onWindows, readonly }: {
  environment: Environment; data: AppState; onClose: () => void; onEdit: () => void; onFocus: (handle: string) => void;
  onWindows: () => void; readonly: boolean
}) {
  const env = environment
  const group = data.groups.find(item => item.id === env.groupId)
  const profileAccount = account(env)
  return <aside className="drawer" aria-label="环境详情">
    <div className="drawer-top"><h2>环境详情</h2><button className="icon-button" title="关闭环境详情" aria-label="关闭环境详情" onClick={onClose}><X size={19} /></button></div>
    <div className="drawer-scroll">
      <div className="drawer-intro"><span className="environment-symbol"><AppWindow size={25} /></span><h3>{env.name}</h3><div><StatusBadge status={env.status} />{group && <span className="tag" style={{ '--group-color': group.color } as React.CSSProperties}><i />{group.name}</span>}</div></div>
      <section className="drawer-section">
        <dl><dt>账号</dt><dd>{profileAccount || '未知'}</dd>
          <dt>账号来源</dt><dd>{env.manualAccountLabel ? '手填备注' : profileAccount ? 'Chrome 配置' : '待识别'}</dd>
          <dt>最后使用</dt><dd>{formatDate(env.lastUsedAt)}</dd>
          {env.managementMode && <><dt>管理模式</dt><dd>{env.managementMode === 'enhanced' ? '增强管理' : env.managementMode === 'basic' ? '基础管理' : env.managementMode}</dd></>}
        </dl>
        {env.lastError && <InfoBox error>{env.lastError}</InfoBox>}
        {env.needsBinding && <InfoBox>此环境需要重新绑定。请在启动设置中选择本机的 Chrome 程序和用户数据根目录。</InfoBox>}
      </section>
      <section className="drawer-section">
        <div className="drawer-section-title"><h4>启动设置</h4><button className="text-button" disabled={readonly} onClick={onEdit}>编辑</button></div>
        <dl><dt>用户数据根目录</dt><dd className="path-display">{env.userDataDir}</dd>
          <dt>Chrome 程序</dt><dd className="path-display">{env.chromeExePath}</dd>
          <dt>启动 Profile</dt><dd>{env.launchProfileDir || 'Chrome 默认选择'}</dd></dl>
      </section>
      <section className="drawer-section">
        <div className="drawer-section-title"><h4>Chrome Profile</h4><span className="tag">{env.profiles.length}</span></div>
        {env.profiles.length > 1 && <p>这些 Profile 共享同一个浏览器进程。</p>}
        {!env.profiles.length && <p>未读取到 Profile 元数据。</p>}
        {env.profiles.map(item => <div className="profile-entry" key={item.directory}>
          <span className="profile-initial">{(item.name || item.email || item.directory).slice(0, 1).toUpperCase()}</span>
          <div className="entry-copy"><strong>{item.name || item.directory}</strong><span>{item.email || item.directory}</span></div>
          {item.name && <span className="profile-directory">{item.directory}</span>}
        </div>)}
      </section>
      <section className="drawer-section">
        <div className="drawer-section-title"><h4>窗口</h4><span className="tag">{env.windows.length}</span></div>
        {!env.windows.length && <p>当前没有可见窗口。</p>}
        {env.windows.length > 1 && !readonly && <button className="button compact" onClick={onWindows}>选择要定位的窗口</button>}
        {env.windows.map((item, index) => <button className="window-entry" key={item.handle} disabled={readonly} onClick={() => onFocus(item.handle)}>
          <AppWindow size={16} /><span>{item.title || `窗口 ${index + 1}`}</span><ExternalLink size={13} />
        </button>)}
      </section>
    </div>
  </aside>
}

type PanelProps = { data: AppState; onDialog: (dialog: DialogState) => void; readonly: boolean }

export function WorkspacePanel({ data, onDialog, onRestore, readonly }: PanelProps & { onRestore: (id: string) => void }) {
  return <section className="surface content-panel">
    <div className="panel-heading"><div><h2>工作区快照</h2><p>记录运行环境与窗口位置，便于继续上次工作。</p></div>
      <button className="button primary" disabled={readonly} onClick={() => onDialog({ kind: 'snapshots' })}><Layers size={16} />保存当前工作区</button></div>
    {data.snapshots.length > 0
      ? <div className="panel-list">{data.snapshots.map(item => <SnapshotEntry key={item.id} title={item.name} createdAt={item.createdAt} environmentCount={item.environmentCount}
        action={<button className="button compact" disabled={readonly} onClick={() => onRestore(item.id)}>恢复</button>} />)}</div>
      : <EmptyMessage icon={<PanelTop size={25} />} title="还没有工作区快照" description="打开要保存的 Chrome 后，点击「保存当前工作区」。" />}
  </section>
}

export function BackupPanel({ data, onDialog, readonly, rollback }: PanelProps & { rollback: () => Promise<void> }) {
  const targets = data.backupTargets
  const directoryCount = targets?.length ?? data.environments.length
  const profileCount = targets?.reduce((total, item) => total + item.profileCount, 0) ?? data.environments.reduce((total, item) => total + item.profiles.length, 0)
  return <div className="page-stack">
    {data.pendingRestore && <InfoBox error>
      <strong>发现中断的恢复任务</strong>
      {data.pendingRestore.path && <span>恢复中的目标目录：{data.pendingRestore.path}</span>}
      {data.pendingRestore.stagingPath && <span>未完成的暂存目录：{data.pendingRestore.stagingPath}</span>}
      <span>下面的目录可能已写入数据。验证目录内容后，可在环境详情中手动重新绑定。</span>
      {Object.entries(data.pendingRestore.restored || {}).map(([id, path]) => <span key={id}>{data.environments.find(item => item.id === id)?.name || id}：{path}</span>)}
    </InfoBox>}
    <section className="surface content-panel">
      <div className="panel-heading">
        <div><h2>Chrome 数据备份</h2><p>发现 {directoryCount} 个数据目录、{profileCount} 个 Profile。精简备份跳过可重建缓存，保留站点数据。</p></div>
        <button className="button primary" disabled={readonly} onClick={() => onDialog({ kind: 'exportData', mode: 'compact' })}><Archive size={16} />精简备份</button>
      </div>
      <div className="panel-list">
        <SettingsEntry icon={<Archive size={20} />} title="完整备份" description="将所选目录中的 Chrome 资料和缓存保存为加密 ZIP。" disabled={readonly} onClick={() => onDialog({ kind: 'exportData' })} />
        <SettingsEntry icon={<FileArchive size={20} />} title="仅导出管理配置" description="保存 MultiChrome 分组、目录绑定、备注、设置与工作区。" onClick={() => onDialog({ kind: 'exportConfig' })} />
        <SettingsEntry icon={<HardDriveDownload size={20} />} title="从 ZIP 恢复" description="验证备份内容，再应用管理配置或恢复到新目录。" onClick={() => onDialog({ kind: 'restoreBackup' })} />
      </div>
      <div className="settings-body"><InfoBox>精简备份和完整备份均需设置密码。ZIP 内的 <code>data/</code> 保存 Chrome 资料，<code>config.json</code> 保存管理配置。</InfoBox></div>
    </section>
    <section className="surface content-panel">
      <div className="panel-heading"><div><h2>回退导入</h2><p>恢复最近一次导入前的 MultiChrome 配置。</p></div>
        <button className="button" disabled={readonly} onClick={() => onDialog({ kind: 'confirm', title: '回退管理配置', description: '将 MultiChrome 配置还原为最近一次导入前的版本。', submit: '确认回退', danger: true, action: rollback })}>回退配置</button></div>
    </section>
  </div>
}

const themes: { value: Theme; label: string; icon: ReactNode }[] = [
  { value: 'system', label: '跟随系统', icon: <Monitor size={18} /> },
  { value: 'light', label: '浅色', icon: <Sun size={18} /> },
  { value: 'dark', label: '深色', icon: <Moon size={18} /> },
]
export function SettingsPanel({ data, theme, setTheme, readonly, compact, setCompact, save, onBackup }: {
  data: AppState; theme: Theme; setTheme: (theme: Theme) => Promise<void>; readonly: boolean; compact: boolean;
  setCompact: (compact: boolean) => void; save: (settings: Settings) => Promise<void>; onBackup: () => void
}) {
  const source = data.settings
  const [draft, setDraft] = useState(source)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    setDraft(source)
  }, [source.concurrency, source.restoreOnStart, source.defaultRows, source.defaultColumns, source.minimizeToTray, source.enhancedManagement])
  async function run(action: () => Promise<void>) {
    setError(''); setBusy(true)
    try { await action() } catch (caught) { setError(readableError(caught)) } finally { setBusy(false) }
  }
  function change<Key extends keyof Settings>(key: Key, value: Settings[Key]) {
    setDraft(current => ({ ...current, [key]: value }))
  }
  return <div className="page-stack">
    <section className="surface content-panel">
      <div className="panel-heading">
        <div><h2>备份本机 Chrome 数据</h2><p>将数据目录及其中的所有 Profile 保存为加密 ZIP。</p></div>
        <button className="button primary" disabled={readonly} onClick={onBackup}><Archive size={16} />备份完整 Chrome 数据</button>
      </div>
    </section>
    <section className="surface content-panel">
      <div className="panel-heading"><div><h2>外观</h2><p>为自己的桌面选择主题与环境列表行高。</p></div><Settings2 size={18} className="muted" /></div>
      <div className="settings-body">
        <div className="form-list-heading"><strong>应用主题</strong></div>
        <div className="theme-options">{themes.map(item => <button key={item.value} className="theme-choice" aria-pressed={theme === item.value} disabled={busy} onClick={() => void run(() => setTheme(item.value))}>{item.icon}{item.label}</button>)}</div>
        <label className="checkbox-label"><input type="checkbox" checked={compact} onChange={event => setCompact(event.target.checked)} />使用紧凑列表</label>
      </div>
    </section>
    <section className="surface content-panel">
      <div className="panel-heading"><div><h2>启动与窗口</h2><p>设置批量任务、默认网格与退出行为。</p></div></div>
      <form className="settings-body" onSubmit={event => { event.preventDefault(); void run(() => save({ ...draft, theme })) }}>
        <div className="form-grid settings-numbers">
          <Field label="启动并发数"><input type="number" required min={1} max={8} disabled={readonly} value={Number.isNaN(draft.concurrency) ? '' : draft.concurrency} onChange={event => change('concurrency', event.target.valueAsNumber)} /></Field>
          <Field label="默认布局行数"><input type="number" required min={1} max={12} disabled={readonly} value={Number.isNaN(draft.defaultRows) ? '' : draft.defaultRows} onChange={event => change('defaultRows', event.target.valueAsNumber)} /></Field>
          <Field label="默认布局列数"><input type="number" required min={1} max={12} disabled={readonly} value={Number.isNaN(draft.defaultColumns) ? '' : draft.defaultColumns} onChange={event => change('defaultColumns', event.target.valueAsNumber)} /></Field>
        </div>
        <label className="checkbox-label"><input type="checkbox" disabled={readonly} checked={draft.restoreOnStart} onChange={event => change('restoreOnStart', event.target.checked)} />启动 MultiChrome 时恢复上次工作区</label>
        {draft.minimizeToTray !== undefined && <label className="checkbox-label"><input type="checkbox" disabled={readonly} checked={draft.minimizeToTray} onChange={event => change('minimizeToTray', event.target.checked)} />关闭主窗口时最小化到托盘</label>}
        {draft.enhancedManagement !== undefined && <label className="checkbox-label"><input type="checkbox" disabled={readonly} checked={draft.enhancedManagement} onChange={event => change('enhancedManagement', event.target.checked)} />为独立数据目录启用增强管理</label>}
        {data.logDirectory && <Field label="日志目录"><input readOnly value={data.logDirectory} /></Field>}
        {error && <InfoBox error>{error}</InfoBox>}
        <div><button className="button primary" type="submit" disabled={readonly || busy}>保存设置</button></div>
      </form>
    </section>
  </div>
}

export function JobsPanel({ jobs, onCancel, onClose }: { jobs: Job[]; onCancel: (id: string) => void; onClose: () => void }) {
  const [jobId, setJobId] = useState<string>()
  const current = jobs.find(item => item.id === jobId) || jobs[0]
  const failing = current?.items.filter(item => item.state === 'failed').length || 0
  const successes = current?.items.filter(item => ['succeeded', 'success', 'done', 'completed'].includes(item.state)).length || 0
  const pending = current && ['queued', 'running', 'pending'].includes(current.state)
  const stage = current && backupProgress(current)
  return <section className="jobs-panel" aria-label="操作队列">
    <div className="jobs-heading"><div><Clock3 size={17} /><h2>操作队列</h2></div><button className="icon-button" title="收起任务队列" aria-label="收起任务队列" onClick={onClose}><X size={17} /></button></div>
    {!current ? <EmptyMessage icon={<Clock3 size={23} />} title="没有操作记录" description="批量操作、工作区恢复和备份进度会显示在此处。" /> :
      <div className="jobs-content">
        <div className="jobs-summary">
          <select aria-label="查看操作任务" value={current.id} onChange={event => setJobId(event.target.value)}>{jobs.map(item => <option key={item.id} value={item.id}>{item.label} · {jobLabels[item.state] || item.state}</option>)}</select>
          {!stage && <><strong>{current.completed}/{current.total}</strong><span>成功 {successes}</span><span>失败 {failing}</span></>}
          {pending && <button className="button compact" onClick={() => onCancel(current.id)}>{/备份|导出|归档|ZIP/.test(current.label) ? '取消任务' : '取消待执行项'}</button>}
        </div>
        {stage ? <div className="job-stage">
          <div className="job-stage-caption"><strong>{stage.label}</strong>{stage.detail && <span>{stage.detail}</span>}{stage.percent != null && <span>{stage.percent}%</span>}</div>
          <progress max={100} value={stage.percent} aria-label={`${stage.label}进度`} />
        </div> : <progress max={Math.max(current.total, 1)} value={current.completed} aria-label="任务进度" />}
        <div className="job-items">{current.items.map(item => <details className="job-item" key={item.id}>
          <summary><span>{item.name}</span><span className={item.state === 'failed' ? 'job-error' : ''}>{item.state === 'running' && item.message ? item.message : jobLabels[item.state] || item.state}</span>{item.message && <Ellipsis size={16} />}</summary>
          {item.message && <p>{item.message}</p>}
        </details>)}</div>
      </div>}
  </section>
}
