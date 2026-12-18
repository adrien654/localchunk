import { useState } from 'react';
import type { AppInfo, PlayitView } from '../shared/types';
import { call } from './api';
import { AboutCard } from './AboutCard';
import type { Notify, NotifyError } from './App';

const PHASE: Record<PlayitView['phase'], string> = {
  off: 'Agent arrêté (il démarre avec un serveur en mode playit)',
  starting: 'Connexion à playit.gg…',
  running: 'Connecté',
  'invalid-secret': 'Clé refusée',
  'over-limit': 'Limite de l\'offre atteinte',
  error: 'Erreur',
  blocked: 'Bloqué par sécurité',
};

export function Settings(props: { info: AppInfo; playit: PlayitView | null; onChanged: () => void; notify: Notify; notifyError: NotifyError }) {
  const { info } = props;
  const [confirmPlayit, setConfirmPlayit] = useState(false);
  const [busy, setBusy] = useState(false);

  async function run(fn: () => Promise<unknown>, ok?: string) {
    setBusy(true);
    try {
      await fn();
      if (ok) props.notify({ kind: 'info', message: ok });
      props.onChanged();
    } catch (e) {
      props.notifyError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="header">
        <div className="grow">
          <h2>Paramètres</h2>
          <div className="meta">Réglages de l'application (valables pour tous les serveurs)</div>
        </div>
      </div>
      <div className="content">
        <AboutCard notify={props.notify} notifyError={props.notifyError} />
        {info.platform === 'win32' && (
        <div className="card">
          <div className="row">
            <h3 className="grow" style={{ margin: 0 }}>
              playit.gg, pour jouer avec des amis hors de ton Wi-Fi
            </h3>
            <span className={`badge ${info.settings.playitEnabled ? 'on' : ''}`}>{info.settings.playitEnabled ? 'Activé' : 'Désactivé'}</span>
          </div>
          <p className="muted small">
            playit.gg crée un tunnel sortant : tes amis rejoignent par une adresse playit, sans ouvrir de port sur ta box. Seul le port Minecraft passe par le tunnel, jamais cette application. Désactivé par défaut : une fois activé ici, tu choisis serveur par serveur s'il utilise playit.
          </p>
          {!info.settings.playitEnabled ? (
            <button className="primary" disabled={busy} onClick={() => setConfirmPlayit(true)}>
              Activer playit.gg…
            </button>
          ) : (
            <PlayitCard playit={props.playit} busy={busy} run={run} />
          )}
        </div>
        )}

        <div className="card">
          <h3>Dossier des backups</h3>
          <div className="row">
            <code className="grow small" style={{ wordBreak: 'break-all' }}>
              {info.backupsRoot}
            </code>
            <button
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  const r = await call<string | null>('settings:chooseBackupsRoot');
                  if (r) props.notify({ kind: 'info', message: 'Dossier des backups modifié.', hint: 'Les nouveaux backups iront là. Les anciens restent dans l\'ancien dossier.' });
                })
              }
            >
              Changer…
            </button>
            <button className="ghost" onClick={() => void call('backups:openFolder').catch(props.notifyError)}>
              Ouvrir
            </button>
          </div>
          <div className="muted small" style={{ marginTop: 6 }}>
            Un disque dur externe est idéal : si ton PC tombe en panne, tes mondes sont ailleurs. L'application te prévient si le disque n'est pas branché ou s'il manque de place.
          </div>
        </div>

        <div className="card">
          <label className="switch">
            <input type="checkbox" checked={info.settings.notifications} disabled={busy} onChange={(e) => void run(() => call('settings:setNotifications', { enabled: e.target.checked }), e.target.checked ? 'Notifications activées.' : 'Notifications désactivées.')} />
            <b>Notifications Windows</b>
          </label>
        </div>

        <div className="card">
          <h3>Rétention des backups</h3>
          <div className="row">
            <span className="grow small">Nombre de backups gardés par serveur (les plus anciens sont supprimés automatiquement ; les backups épinglés ne sont jamais supprimés).</span>
            <select
              value={info.settings.retention}
              disabled={busy}
              onChange={(e) => void run(() => call('settings:setRetention', { count: Number(e.target.value) }), 'Rétention modifiée.')}
              style={{ width: 120 }}
            >
              {[3, 5, 10, 20, 30, 50, 100].map((n) => (
                <option key={n} value={n}>
                  {n} backups
                </option>
              ))}
            </select>
          </div>
        </div>

        <div className="card">
          <h3>Dossier des serveurs</h3>
          <code className="small" style={{ wordBreak: 'break-all' }}>
            {info.serversRoot}
          </code>
        </div>

        <div className="card">
          <h3>À propos</h3>
          <div className="small muted">
            Version {info.version}. {(info.totalRamMb / 1024).toFixed(0)} Go de RAM, dont {info.reservedRamMb / 1024} Go toujours réservés à Windows.
          </div>
        </div>
      </div>

      {confirmPlayit && (
        <div className="overlay">
          <div className="modal">
            <h2 style={{ marginBottom: 12 }}>Activer playit.gg ?</h2>
            <p>Avec playit, un serveur devient joignable depuis Internet par une adresse publique. Ce qui reste en place pour te protéger :</p>
            <ul className="small">
              <li>mode en ligne obligatoire (comptes Minecraft officiels uniquement) ;</li>
              <li>whitelist obligatoire tant que le tunnel est ouvert ;</li>
              <li>seul le port Minecraft passe par le tunnel, jamais l'application, RCON ou autre chose ;</li>
              <li>aucun port ouvert sur ta box.</li>
            </ul>
            <div className="actions">
              <button className="ghost" onClick={() => setConfirmPlayit(false)}>
                Annuler
              </button>
              <button
                className="primary"
                onClick={() => {
                  setConfirmPlayit(false);
                  void run(() => call('settings:setPlayit', { enabled: true }), 'playit.gg activé.');
                }}
              >
                Activer
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}

function PlayitCard({ playit: p, busy, run }: { playit: PlayitView | null; busy: boolean; run: (fn: () => Promise<unknown>, ok?: string) => Promise<void> }) {
  const [confirmUnlink, setConfirmUnlink] = useState(false);
  if (!p) return <div className="muted">Chargement…</div>;
  const bad = ['invalid-secret', 'over-limit', 'error', 'blocked'].includes(p.phase);
  return (
    <>
      {!p.linked && !p.claimUrl && (
        <>
          <p className="small">
            Étape 1 : lie l'application à ton compte playit. Ton navigateur s'ouvre sur la page officielle playit.gg : connecte-toi (ou crée un compte) et accepte l'ajout de l'agent « LocalChunk ». La clé de l'agent est ensuite chiffrée sur ce PC ; elle n'apparaît jamais à l'écran.
          </p>
          <div className="alert info small">Conseil sécurité : utilise un compte playit dédié à cette application. L'app refuse d'ouvrir un tunnel qui pointerait vers autre chose que tes serveurs Minecraft en mode playit.</div>
        </>
      )}
      {p.claimUrl && (
        <div className="alert info">
          En attente de ta validation sur playit.gg… (une page s'est ouverte dans ton navigateur)
          <div className="hint">Si elle ne s'est pas ouverte, recommence la liaison.</div>
        </div>
      )}
      {p.message && !p.claimUrl && <div className={`alert ${bad ? 'warn' : 'info'}`}>{p.message}</div>}
      {p.linked && (
        <div className="card" style={{ background: 'var(--bg)' }}>
          <div className="row">
            <span className={p.phase === 'running' ? 'dot on' : bad ? 'dot bad' : 'dot'} />
            <b className="grow">Compte lié. État de l'agent : {PHASE[p.phase].toLowerCase()}</b>
            <span className="muted small">agent officiel v{p.agentVersion}</span>
          </div>
          {p.accountStatus === 'guest' && <div className="alert warn small" style={{ marginTop: 8 }}>Compte invité playit : pense à le convertir en vrai compte sur playit.gg pour ne pas perdre tes tunnels.</div>}
          {p.tunnels.length > 0 && (
            <table style={{ marginTop: 8 }}>
              <thead>
                <tr>
                  <th>Adresse publique</th>
                  <th>Port local</th>
                  <th>État</th>
                </tr>
              </thead>
              <tbody>
                {p.tunnels.map((t) => (
                  <tr key={t.id}>
                    <td>
                      <code>{t.address}</code>
                    </td>
                    <td>{t.port}</td>
                    <td>{t.disabled ? `désactivé${t.reason ? ` (${t.reason})` : ''}` : 'actif'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {p.pending.length > 0 && <div className="muted small">En préparation : {p.pending.join(', ')}</div>}
          {p.notices.map((n) => (
            <div key={n} className="alert warn small" style={{ marginTop: 6 }}>
              playit.gg : {n}
            </div>
          ))}
        </div>
      )}
      <div className="muted small" style={{ margin: '8px 0' }}>
        Offre gratuite playit : 4 ports, soit environ 4 serveurs joignables depuis Internet en même temps. Utiliser plusieurs comptes pour dépasser cette limite est interdit par les conditions de playit.
      </div>
      <div className="row" style={{ flexWrap: 'wrap' }}>
        {!p.linked && !p.claimUrl && (
          <button className="primary" disabled={busy} onClick={() => void run(() => call('playit:link'))}>
            Lier mon compte playit…
          </button>
        )}
        {p.claimUrl && (
          <button disabled={busy} onClick={() => void run(() => call('playit:cancelLink'))}>
            Annuler la liaison
          </button>
        )}
        {p.linked && (
          <button disabled={busy} onClick={() => void call('playit:openAccount')}>
            Gérer mes tunnels sur playit.gg
          </button>
        )}
        {p.phase === 'blocked' && (
          <button disabled={busy} onClick={() => void run(() => call('playit:retry'))}>
            J'ai corrigé mes tunnels : réessayer
          </button>
        )}
        {p.linked && (
          <button className="danger" disabled={busy} onClick={() => setConfirmUnlink(true)}>
            Délier le compte
          </button>
        )}
        <button className="ghost" disabled={busy} onClick={() => void run(() => call('settings:setPlayit', { enabled: false }), 'playit.gg désactivé.')}>
          Désactiver playit.gg
        </button>
      </div>
      {confirmUnlink && (
        <div className="overlay">
          <div className="modal">
            <h2 style={{ marginBottom: 12 }}>Délier le compte playit ?</h2>
            <p>L'agent est arrêté et sa clé est effacée de ce PC. Tes serveurs en mode playit ne seront plus joignables depuis Internet. Pour retirer complètement l'agent, supprime-le aussi sur playit.gg.</p>
            <div className="actions">
              <button className="ghost" onClick={() => setConfirmUnlink(false)}>
                Annuler
              </button>
              <button
                className="danger"
                onClick={() => {
                  setConfirmUnlink(false);
                  void run(() => call('playit:unlink'));
                }}
              >
                Délier
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
