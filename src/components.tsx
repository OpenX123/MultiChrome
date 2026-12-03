import { useEffect, useRef, type ReactNode } from 'react'
import { AppWindow, ChevronRight, FolderOpen, PanelTop, X } from 'lucide-react'
import { formatDate, statusLabel, type Status } from './api'

export function BrandMark() {
  return <span className="brand-mark" aria-hidden="true"><span /><span /><span /></span>
}

export function StatusBadge({ status }: { status: Status }) {
  return <span className={`status status-${status}`}><i />{statusLabel[status] || '未知'}</span>
}

export function EmptyArtwork() {
  return <div className="window-art" aria-hidden="true">
    <div className="art-orbit art-orbit-top" /><div className="art-orbit art-orbit-bottom" />
    <div className="art-back art-window"><div><i /><i /><i /></div></div>
    <div className="art-middle art-window"><div><i /><i /><i /></div></div>
    <div className="art-front art-window"><div><i /><i /><i /><span /></div>
      <section><AppWindow size={23} /><span><i /><i /></span></section>
    </div>
  </div>
}

export function EmptyMessage({ icon, title, description, actions }: { icon?: ReactNode, title: string, description: string, actions?: ReactNode }) {
  return <div className="empty-message">{icon && <div className="empty-icon">{icon}</div>}
    <h3>{title}</h3><p>{description}</p>{actions && <div className="empty-actions">{actions}</div>}
  </div>
}

export function Modal({ title, description, icon, children, onClose, wide = false }: {
  title: string; description?: string; icon?: ReactNode; children: ReactNode; onClose: () => void; wide?: boolean
}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = ref.current
    dialog?.showModal()
    return () => dialog?.close()
  }, [])
  return <dialog className={`modal ${wide ? 'modal-wide' : ''}`} ref={ref} aria-labelledby="dialog-title" onCancel={event => { event.preventDefault(); onClose() }}
    onClick={event => { if (event.target === ref.current) onClose() }}>
    <div className="modal-inner">
      <div className="modal-header">
        {icon && <div className="modal-symbol">{icon}</div>}
        <div><h2 id="dialog-title">{title}</h2>{description && <p>{description}</p>}</div>
        <button type="button" className="icon-button modal-close" title="关闭" aria-label="关闭弹窗" onClick={onClose}><X size={18} /></button>
      </div>
      {children}
    </div>
  </dialog>
}

export function FormFooter({ busy, submit, onClose, danger, disabled }: { busy?: boolean; submit: string; onClose: () => void; danger?: boolean; disabled?: boolean }) {
  return <div className="form-footer">
    <button type="button" className="button" onClick={onClose}>取消</button>
    <button type="submit" className={`button ${danger ? 'danger' : 'primary'}`} disabled={busy || disabled}>{busy ? '正在处理…' : submit}</button>
  </div>
}

export function InfoBox({ children, error = false }: { children: ReactNode; error?: boolean }) {
  return <div className={`info-box ${error ? 'info-error' : ''}`} role={error ? 'alert' : undefined}>{children}</div>
}

export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return <label className="field"><span>{label}</span>{children}{hint && <small>{hint}</small>}</label>
}

export function PathControl({ label, value, placeholder, onChange, onChoose, required = true }: {
  label: string; value: string; placeholder?: string; onChange?: (value: string) => void; onChoose: () => void; required?: boolean
}) {
  return <div className="field">
    <label className="field-label">{label}<span className="path-row"><input aria-label={label} type="text" required={required} readOnly={!onChange} value={value} placeholder={placeholder} onChange={event => onChange?.(event.target.value)} />
      <button type="button" className="button compact" onClick={onChoose}><FolderOpen size={15} />选择</button></span>
    </label>
  </div>
}

export function SnapshotEntry({ title, createdAt, environmentCount, action }: { title: string; createdAt: string | number; environmentCount?: number; action?: ReactNode }) {
  return <div className="snapshot-entry"><div className="snapshot-symbol"><PanelTop size={19} /></div>
    <div className="entry-copy"><strong>{title}</strong><span>{formatDate(createdAt)}{environmentCount === undefined ? '' : ` · ${environmentCount} 个环境`}</span></div>{action}
  </div>
}

export function SettingsEntry({ icon, title, description, disabled, onClick }: { icon: ReactNode; title: string; description: string; disabled?: boolean; onClick: () => void }) {
  return <button className="settings-entry" disabled={disabled} onClick={onClick}>
    <div className="snapshot-symbol">{icon}</div>
    <div className="entry-copy"><strong>{title}</strong><span>{description}</span></div>
    <ChevronRight size={16} className="muted" />
  </button>
}
