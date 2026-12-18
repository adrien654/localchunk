import { useEffect, useState } from 'react';
import { COPYRIGHT, LICENSE_NAME, MOJANG_DISCLAIMER, PROJECT_URL } from '../shared/project';
import { call, on } from './api';
import type { Notify, NotifyError } from './App';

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
  disabled: 'Mises à jour automatiques non configurées dans cette version',
  idle: 'En attente',
  checking: 'Recherche de mise à jour…',
  'up-to-date': 'À jour',
  downloading: 'Téléchargement et vérification…',
  ready: 'Mise à jour prête',
  error: 'Vérification impossible pour le moment',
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
        <h3 className="grow" style={{ margin: 0 }}>
          LocalChunk {u.current}
          {u.portable ? ' (portable)' : ''}
        </h3>
        <span className={`badge ${u.status === 'up-to-date' ? 'on' : u.status === 'ready' ? 'warn' : ''}`}>{u.status === 'ready' ? `Version ${u.available} prête` : LABEL[u.status]}</span>
      </div>
      {u.status === 'downloading' && (
        <div className="progress">
          <div style={{ width: `${Math.round((u.progress ?? 0) * 100)}%` }} />
        </div>
      )}
      {u.manualUrl && u.available && (
        <div className="alert info small row" style={{ marginTop: 8 }}>
          <span className="grow">La version {u.available} est disponible. Installe le nouveau paquet .deb (ton système demandera ton mot de passe).</span>
          <button className="primary" onClick={() => void call('app:openReleases').catch(notifyError)}>
            Télécharger
          </button>
        </div>
      )}
      {u.notes && u.available && <p className="small" style={{ whiteSpace: 'pre-wrap', marginTop: 8 }}>Nouveautés de la {u.available} : {u.notes}</p>}
      {u.status !== 'disabled' && (
        <>
          <label className="switch" style={{ marginTop: 10 }}>
            <input type="checkbox" checked={u.auto} onChange={(e) => void call('update:setAuto', { on: e.target.checked }).then(() => setU({ ...u, auto: e.target.checked }), notifyError)} />
            Mises à jour automatiques (téléchargées en arrière-plan, installées à la fermeture de l'application)
          </label>
          <div className="row" style={{ marginTop: 10 }}>
            <button disabled={u.status === 'checking' || u.status === 'downloading'} onClick={() => act('update:check')}>
              Vérifier maintenant
            </button>
            {u.status === 'ready' && (
              <button className="primary" onClick={() => void call('update:install').then(() => notify({ kind: 'info', message: 'Installation de la mise à jour : les serveurs allumés sont arrêtés proprement, puis LocalChunk redémarre.' }), notifyError)}>
                Redémarrer et mettre à jour
              </button>
            )}
          </div>
          <div className="muted small" style={{ marginTop: 6 }}>Chaque mise à jour est vérifiée (signature du projet + empreinte SHA-512) avant d'être installée.</div>
        </>
      )}
      <div className="small muted" style={{ marginTop: 12 }}>
        {COPYRIGHT}. Logiciel libre et gratuit, sous licence {LICENSE_NAME}, SANS AUCUNE GARANTIE.{' '}
        {PROJECT_URL && (
          <button className="link" onClick={() => void call('app:openProject').catch(notifyError)}>
            Code source
          </button>
        )}
        <button className="link" onClick={() => void call('app:openNotices').catch(notifyError)}>
          Composants tiers
        </button>
        <div style={{ marginTop: 6 }}>{MOJANG_DISCLAIMER}</div>
      </div>
    </div>
  );
}
