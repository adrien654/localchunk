import type { MetricsSample, ServerView } from '../shared/types';
import { SERVER_TYPE_INFO } from '../shared/types';
import { LineChart } from './Chart';
import { dotClass, statusLabel, type NotifyError } from './App';
import { call } from './api';
import { t, tj } from '../shared/i18n';

export function Home(props: { metrics: MetricsSample[]; servers: ServerView[]; onSelect: (id: string) => void; onCreate: () => void; notifyError: NotifyError }) {
  const m = props.metrics;
  const last = m[m.length - 1];
  const totalGb = last ? last.ramTotalMb / 1024 : 16;
  const running = props.servers.filter((s) => s.status === 'running' || s.status === 'starting');
  const reservedByServers = running.reduce((a, s) => a + s.ramMb, 0);

  return (
    <>
      <div className="header">
        <div className="grow">
          <h2>{t('Accueil')}</h2>
          <div className="meta">{tj('Utilisation de ton PC en direct. {0} serveur(s) allumé(s), {1} Go de RAM réservés aux serveurs.', running.length, (reservedByServers / 1024).toFixed(1))}</div>
        </div>
        <button className="primary" onClick={props.onCreate}>{t('Nouveau serveur')}</button>
      </div>
      <div className="content">
        <div className="grid3">
          <div className="card">
            <LineChart label={t('Processeur (CPU)')} unit="%" max={100} color="#6fb3a0" points={m.map((s) => ({ t: s.t, v: s.cpu }))} />
          </div>
          <div className="card">
            <LineChart
              label={t('Mémoire (RAM)')}
              unit={t('Go')}
              max={Math.round(totalGb)}
              color="#d8b25a"
              points={m.map((s) => ({ t: s.t, v: s.ramUsedMb / 1024 }))}
              valueText={last ? `${(last.ramUsedMb / 1024).toFixed(1)} / ${totalGb.toFixed(0)} ${t('Go')}` : '—'}
            />
          </div>
          <div className="card">
            <LineChart label={t('Carte graphique (GPU)')} unit="%" max={100} color="#a98bd1" points={m.map((s) => ({ t: s.t, v: s.gpu }))} />
            {last && last.gpu === null && <div className="muted small">{t('Windows ne fournit pas cette mesure sur ce PC.')}</div>}
          </div>
        </div>

        <div className="card">
          <h3>{t('Mes serveurs')}</h3>
          {props.servers.length === 0 && <div className="muted">{t('Aucun serveur pour l\'instant.')}</div>}
          {props.servers.length > 0 && (
            <table>
              <thead>
                <tr>
                  <th>{t('Serveur')}</th>
                  <th>{t('État')}</th>
                  <th>{t('Joueurs')}</th>
                  <th>{t('CPU')}</th>
                  <th>{t('RAM utilisée')}</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {props.servers.map((s) => {
                  const sm = last?.servers[s.id];
                  return (
                    <tr key={s.id} className="clickable" onClick={() => props.onSelect(s.id)}>
                      <td>
                        <div className="row">
                          <span className={dotClass(s.status)} />
                          <div>
                            {s.name}
                            <div className="muted small">
                              {SERVER_TYPE_INFO[s.type].label} {s.mcVersion}
                            </div>
                          </div>
                        </div>
                      </td>
                      <td>{statusLabel(s.status)}</td>
                      <td>{s.status === 'running' ? s.players.length : '—'}</td>
                      <td>{sm ? `${sm.cpu} %` : '—'}</td>
                      <td>{sm ? `${(sm.ramMb / 1024).toFixed(1)} / ${s.ramMb / 1024} ${t('Go')}` : '—'}</td>
                      <td className="act" onClick={(e) => e.stopPropagation()}>
                        {(s.status === 'stopped' || s.status === 'crashed') && (
                          <button className="primary" onClick={() => void call<{ ok: boolean; confirm?: string }>('server:start', { id: s.id, force: false }).then((r) => (r.ok ? undefined : props.onSelect(s.id)), props.notifyError)}>{t('Démarrer')}</button>
                        )}
                        {(s.status === 'running' || s.status === 'starting') && <button onClick={() => void call('server:stop', { id: s.id }).catch(props.notifyError)}>{t('Arrêter')}</button>}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
      </div>
    </>
  );
}
