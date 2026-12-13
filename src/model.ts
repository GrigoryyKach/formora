// What the ring offers for a set of files, shared by the drag menu and the panel.
import type { Lists } from './api';
import type { IconName } from './icons';
import { t } from './i18n';
import type { Seg } from './ring';

export type Mode = 'convert' | 'edit';

const EDIT_ICON: Record<string, IconName> = { crop: 'crop', resize: 'resize', compress: 'compress', trim: 'trim', gif: 'gif' };

export function labelOf(mode: Mode, id: string, kind: string | null = null): string {
  if (mode === 'convert') return id === 'audio' ? t('target.audio') : id.toUpperCase();
  if (id === 'crop' && kind === 'video') return t('edit.cropVideo');
  return t(`edit.${id}` as 'edit.crop');
}

export function segments(mode: Mode, lists: Lists): Seg[] {
  if (mode === 'convert') return lists.targets.map((id) => ({ id, label: labelOf('convert', id), icon: id === 'audio' ? ('audio' as IconName) : undefined }));
  return lists.edits.map((id) => ({ id, label: labelOf('edit', id, lists.kind), icon: EDIT_ICON[id] ?? 'pencil' }));
}

export function centerOf(mode: Mode): { icon: IconName; label: string } {
  return mode === 'convert' ? { icon: 'convert', label: t('mode.convert') } : { icon: 'pencil', label: t('mode.edit') };
}

/** The line above the ring: what dropping here would do. */
export function caption(mode: Mode, lists: Lists | null, active: string | null): string {
  if (!lists || !lists.files.length) return t('menu.waiting');
  if (active === 'center') return mode === 'convert' ? t('menu.toEdit') : t('menu.toConvert');
  if (active) return mode === 'convert' ? (active === 'audio' ? t('menu.dropAudio') : t('menu.dropConvert', { fmt: active.toUpperCase() })) : t('menu.dropEdit', { action: labelOf('edit', active, lists.kind) });
  const n = mode === 'convert' ? lists.targets.length : lists.edits.length;
  if (!n) return mode === 'convert' ? t('menu.noTargets') : t('menu.noEdits');
  return mode === 'convert' ? t('menu.hintConvert') : t('menu.hintEdit');
}

/** Mode to start in: Convert, unless the files can only be edited. */
export function startMode(lists: Lists): Mode {
  return lists.targets.length === 0 && lists.edits.length > 0 ? 'edit' : 'convert';
}
