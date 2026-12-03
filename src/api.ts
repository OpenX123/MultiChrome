import { invoke, isTauri } from '@tauri-apps/api/core'
import { open, save } from '@tauri-apps/plugin-dialog'

export type Status = 'stopped' | 'starting' | 'running' | 'background' | 'closing' | 'blocked' | 'unknown' | 'failed'
export type Action = 'start' | 'close' | 'focus' | 'forceClose'
export type Theme = 'system' | 'light' | 'dark'
export type JobState = 'queued' | 'running' | 'completed' | 'succeeded' | 'success' | 'done' | 'failed' | 'cancelled' | 'canceled' | 'partial' | 'skipped' | 'pending'
export type BackupMode = 'full' | 'compact'
export interface Profile { name?: string | null; email?: string | null; directory: string; avatarUrl?: string | null }
export interface BrowserWindow { handle: string; title: string; bounds?: { x: number; y: number; width: number; height: number } }
export interface EnvironmentDraft {
  id?: string
  name: string
  chromeExePath: string
  userDataDir: string
  launchProfileDir?: string | null
  groupId?: string | null
  manualAccountLabel?: string | null
  createDirectory?: boolean
}
export interface Environment extends EnvironmentDraft {
  id: string
  profiles: Profile[]
  status: Status
  windows: BrowserWindow[]
  lastUsedAt?: string | number | null
  lastError?: string | null
  managementMode?: string | null
  needsBinding?: boolean
}
export interface Group { id: string; name: string; color: string }
export interface Account {
  id: string
  name: string
  email?: string | null
  profileDirectory: string
  userDataDir: string
  groupId?: string | null
  archived: boolean
  lastOpenedAt?: number | null
  sortOrder?: number | null
  available: boolean
}
export type AccountAction = 'open' | 'archive' | 'restore' | 'move'
export interface BackupTarget {
  id: string
  name: string
  chromeExePath: string
  userDataDir: string
  profileCount: number
  windowCount: number
  status: 'running' | 'stopped' | 'unknown'
  registered: boolean
}
export interface Settings {
  theme: Theme; concurrency: number; restoreOnStart: boolean; defaultRows: number; defaultColumns: number
  minimizeToTray?: boolean; enhancedManagement?: boolean
}
export interface Snapshot { id: string; name: string; createdAt: string | number; environmentCount?: number }
export interface BackupProgress {
  phase: 'scanning' | 'writing' | 'verifying' | 'checkingSource'
  bytes: number
  totalBytes: number | null
  files: number | null
}
export interface JobItem { id: string; name: string; state: JobState; message?: string | null; progress?: BackupProgress | null }
export interface Job { id: string; label: string; total: number; completed: number; state: JobState; items: JobItem[] }
export interface AppState {
  accounts: Account[]
  backupTargets?: BackupTarget[]
  environments: Environment[]
  groups: Group[]
  settings: Settings
  snapshots: Snapshot[]
  monitors: { id: string; name: string }[]
  jobs: Job[]
  chromePath?: string | null
  logDirectory?: string | null
  scanError?: string | null
  pendingRestore?: { path?: string; stagingPath?: string; restored?: Record<string, string> }
}
export interface Candidate {
  name: string
  chromeExePath: string
  userDataDir: string
  launchProfileDir?: string | null
  windowCount: number
  registered?: boolean
  profiles?: Profile[]
}
export interface BackupPreview {
  kind: 'config' | BackupMode
  version?: number
  encrypted?: boolean
  createdAt: string | number
  environments: { id: string; name: string; bytes: number; userDataDir?: string; chromeExePath?: string; pathStatus?: string }[]
  configCount: number
  groupCount: number
  configuration?: { id: string; name: string; userDataDir: string; pathStatus?: string }[]
  groups?: Group[]
}
export interface BackupEstimate { bytes: number; availableBytes?: number | null; runningIds?: string[] }
export interface ApiResult { jobId?: string; message?: string }
type Request =
  | { type: 'state' | 'scan' | 'rollbackConfig' }
  | { type: 'operateAccounts'; ids: string[]; action: AccountAction; groupId?: string | null }
  | { type: 'reorderAccounts'; ids: string[] }
  | { type: 'saveEnvironment'; environment: EnvironmentDraft }
  | { type: 'importShortcut'; path: string }
  | { type: 'openProfile'; chromeExePath: string; userDataDir: string; profileDirectory: string }
  | { type: 'removeEnvironments'; ids: string[] }
  | { type: 'saveGroup'; group: Omit<Group, 'id'> & { id?: string } }
  | { type: 'removeGroup' | 'restoreSnapshot' | 'cancelJob'; id: string }
  | { type: 'moveEnvironments'; ids: string[]; groupId: string | null }
  | { type: 'operate'; action: Action; ids: string[]; windowHandle?: string }
  | { type: 'arrange'; ids: string[]; rows: number; columns: number; monitorId?: string }
  | { type: 'saveSettings'; settings: Settings }
  | { type: 'saveSnapshot'; name: string }
  | { type: 'estimateBackup'; ids: string[]; mode?: BackupMode }
  | { type: 'backupDestinationSpace'; path: string }
  | { type: 'exportBackup'; path: string; password?: string; ids?: string[]; mode?: BackupMode; closeRunning?: boolean; reopen?: boolean }
  | { type: 'inspectBackup'; path: string; password?: string }
  | { type: 'restoreBackup'; path: string; password?: string; importConfig: boolean; destinations: { id: string; path: string }[] }

export const desktop = isTauri()
export const defaultSettings: Settings = { theme: 'system', concurrency: 2, restoreOnStart: false, defaultRows: 2, defaultColumns: 2, minimizeToTray: false, enhancedManagement: false }
export const emptyState: AppState = { accounts: [], environments: [], groups: [], settings: defaultSettings, snapshots: [], monitors: [], jobs: [] }

export async function api<T = ApiResult>(request: Request): Promise<T> {
  if (!desktop) throw new Error('此操作需要在 Windows 桌面应用中运行。')
  return invoke<T>('api', { request })
}

type FileKind = 'directory' | 'chrome' | 'lnk' | 'zip'
export async function chooseFile(kind: FileKind): Promise<string | null> {
  if (!desktop) throw new Error('请在 Windows 桌面应用中选择文件。')
  const filters = { chrome: { name: 'Chrome 程序', extensions: ['exe'] }, lnk: { name: 'Windows 快捷方式', extensions: ['lnk'] }, zip: { name: 'ZIP 备份', extensions: ['zip'] } }
  return open({ directory: kind === 'directory', multiple: false, filters: kind === 'directory' ? undefined : [filters[kind]] })
}

export async function chooseZip(name: string): Promise<string | null> {
  if (!desktop) throw new Error('请在 Windows 桌面应用中选择保存位置。')
  return save({ defaultPath: name, filters: [{ name: 'ZIP 备份', extensions: ['zip'] }] })
}

export function readableError(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  if (error && typeof error === 'object' && 'message' in error) return String(error.message)
  return '操作未完成，请重试。'
}

export const statusLabel: Record<Status, string> = {
  running: '运行中', stopped: '已停止', background: '后台运行', starting: '启动中',
  closing: '关闭中', blocked: '待处理', unknown: '未知', failed: '失败',
}
export const jobLabels: Record<JobState, string> = {
  queued: '排队中', pending: '待执行', running: '执行中', completed: '已完成', succeeded: '成功',
  success: '成功', done: '已完成', failed: '失败', cancelled: '已取消', canceled: '已取消',
  partial: '部分完成', skipped: '已跳过',
}
export function isActive(status: Status) {
  return status === 'running' || status === 'background' || status === 'starting' || status === 'closing'
}
export function account(environment: Environment) {
  return environment.manualAccountLabel || environment.profiles.find(item => item.email)?.email ||
    environment.profiles.find(item => item.name && item.name !== item.directory)?.name || ''
}
export function formatDate(value?: string | number | null) {
  if (value == null || value === '') return '—'
  const date = new Date(typeof value === 'number' && value < 1e11 ? value * 1000 : value)
  return Number.isNaN(date.getTime()) ? String(value) : new Intl.DateTimeFormat('zh-CN', {
    month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false,
  }).format(date)
}
export function formatBytes(bytes: number) {
  if (!Number.isFinite(bytes) || bytes < 0) return '未知'
  if (bytes < 1024) return `${bytes} B`
  const power = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), 4)
  return `${(bytes / 1024 ** power).toLocaleString('zh-CN', { maximumFractionDigits: 1 })} ${['B', 'KB', 'MB', 'GB', 'TB'][power]}`
}

const backupPhases: Record<BackupProgress['phase'], string> = {
  scanning: '扫描源数据', writing: '写入 ZIP', verifying: '校验 ZIP', checkingSource: '复查源数据',
}

export function backupProgress(job: Job) {
  if (job.state !== 'running') return
  const progress = job.items.find(item => item.state === 'running' && item.progress)?.progress
  if (!progress) return
  const { phase, bytes, totalBytes, files } = progress
  const label = backupPhases[phase]
  if (totalBytes != null && totalBytes > 0) {
    const percent = Math.floor(100 * Math.min(bytes, totalBytes) / totalBytes)
    return { label, percent, detail: `${formatBytes(bytes)} / ${formatBytes(totalBytes)}` }
  }
  return {
    label,
    detail: files == null ? undefined : `已检查 ${files.toLocaleString('zh-CN')} 个文件 · ${formatBytes(bytes)}`,
  }
}
