import { useEffect, useState } from 'react';
import { COPYRIGHT, LICENSE_NAME, MOJANG_DISCLAIMER, PROJECT_URL } from '../shared/project';
import { call, on } from './api';
import type { Notify, NotifyError } from './App';
import { t, tj } from '../shared/i18n';

export interface UpdateView {
  status: 'disabled' | 'idle' | 'checking' | 'up-to-date' | 'downloading' | 'ready' | 'error';
  current: string;
  available: string | null;
  notes: string | null;
  progress: number | null;
  error: string | null;
  auto: boolean;
  portable: boolean;
  checkedAt: string | null;
  manualUrl: string | null;
}

const LABEL: Record<UpdateView['status'], string> = {
  disabled: t('Mises à jour automatiques non configurées dans cette version'),
  idle: t('En attente'),
  checking: t('Recherche de mise à jour…'),
  'up-to-date': t('À jour'),
  downloading: t('Téléchargement et vérification…'),
  ready: t('Mise à jour prête'),
  error: t('Vérification impossible pour le moment'),
};

/** mises à jour signées + licence et mentions légales. */
export function AboutCard({ notify, notifyError }: { notify: Notify; notifyError: NotifyError }) {
  const [u, setU] = useState<UpdateView | null>(null);
  useEffect(() => {
    void call<UpdateView>('update:state').then(setU, notifyError);
    return on<UpdateView>('update:changed', setU);
  }, []);
  if (!u) return null;
  const act = (c: 'update:check' | 'update:install') => void call<UpdateView>(c).then((v) => v && typeof v === 'object' && setU(v), notifyError);
  return (
    <div className="card">
      <div className="row">
        <h3 className="grow" style={{ margin: 0 }}>{tj('LocalChunk {0}{1}', u.current, u.portable ? ' (portable)' : '')}</h3>
        <span className={`badge ${u.status === 'up-to-date' ? 'on' : u.status === 'ready' ? 'warn' : ''}`}>{u.status === 'ready' ? t('Version {0} prête', u.available) : LABEL[u.status]}</span>
      </div>
      {u.status === 'downloading' && (
        <div className="progress">
          <div style={{ width: `${Math.round((u.progress ?? 0) * 100)}%` }} />
        </div>
      )}
      {u.manualUrl && u.available && (
        <div className="alert info small row" style={{ marginTop: 8 }}>
          <span className="grow">{tj('La version {0} est disponible. Installe le nouveau paquet .deb (ton système demandera ton mot de passe).', u.available)}</span>
          <button className="primary" onClick={() => void call('app:openReleases').catch(notifyError)}>{t('Télécharger')}</button>
        </div>
      )}
      {u.notes && u.available && <p className="small" style={{ whiteSpace: 'pre-wrap', marginTop: 8 }}>{tj('Nouveautés de la {0} :', u.available)}{' '}{u.notes}</p>}
      {u.status !== 'disabled' && (
        <>
          <label className="switch" style={{ marginTop: 10 }}>
            <input type="checkbox" checked={u.auto} onChange={(e) => void call('update:setAuto', { on: e.target.checked }).then(() => setU({ ...u, auto: e.target.checked }), notifyError)} />{t('Mises à jour automatiques (téléchargées en arrière-plan, installées à la fermeture de l\'application)')}</label>
          <div className="row" style={{ marginTop: 10 }}>
            <button disabled={u.status === 'checking' || u.status === 'downloading'} onClick={() => act('update:check')}>{t('Vérifier maintenant')}</button>
            {u.status === 'ready' && (
              <button className="primary" onClick={() => void call('update:install').then(() => notify({ kind: 'info', message: t('Installation de la mise à jour : les serveurs allumés sont arrêtés proprement, puis LocalChunk redémarre.') }), notifyError)}>{t('Redémarrer et mettre à jour')}</button>
            )}
          </div>
          <div className="muted small" style={{ marginTop: 6 }}>{t('Chaque mise à jour est vérifiée (signature du projet + empreinte SHA-512) avant d\'être installée.')}</div>
        </>
      )}
      <div className="small muted" style={{ marginTop: 12 }}>{tj('{0}. Logiciel libre et gratuit, sous licence {1}, SANS AUCUNE GARANTIE.{2}', COPYRIGHT, LICENSE_NAME, ' ')}{PROJECT_URL && (
          <button className="link" onClick={() => void call('app:openProject').catch(notifyError)}>{t('Code source')}</button>
        )}
        <button className="link" onClick={() => void call('app:openNotices').catch(notifyError)}>{t('Composants tiers')}</button>
        <div style={{ marginTop: 6 }}>{MOJANG_DISCLAIMER}</div>
      </div>
    </div>
  );
}
