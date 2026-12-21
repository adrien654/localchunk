import { useCallback, useEffect, useState } from 'react';
import type { AppInfo, LogLine, MetricsSample, PlayitView, ProgressEvent, ServerView } from '../shared/types';
import { SERVER_TYPE_INFO } from '../shared/types';
import { call, errorText, on } from './api';
import { lazy, Suspense } from 'react';
const Wizard = lazy(() => import('./Wizard').then((m) => ({ default: m.Wizard })));
import { ServerPanel } from './ServerPanel';
import { Home } from './Home';
import { LanguagePicker } from './LanguagePicker';
import { t } from '../shared/i18n';
const Settings = lazy(() => import('./Settings').then((m) => ({ default: m.Settings })));

const HOME = '__accueil';
const SETTINGS = '__parametres';

export interface Toast {
  id: number;
  kind: 'error' | 'info' | 'warn';
  message: string;
  hint?: string;
}

export type Notify = (t: Omit<Toast, 'id'>) => void;
export type NotifyError = (e: unknown) => void;

export function statusLabel(s: ServerView['status']): string {
  return {
    stopped: t('Éteint'),
    installing: t('Installation…'),
    starting: t('Démarrage…'),
    running: t('En ligne'),
    stopping: t('Arrêt…'),
    'backing-up': t('Backup…'),
    restoring: t('Restauration…'),
    crashed: t('Arrêté (plantage)'),
  }[s];
}

export function dotClass(s: ServerView['status']): string {
  if (s === 'running') return 'dot on';
  if (s === 'crashed') return 'dot bad';
  if (s === 'stopped') return 'dot';
  return 'dot busy';
}

let toastSeq = 0;

export function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [servers, setServers] = useState<ServerView[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [wizard, setWizard] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [logs, setLogs] = useState<Record<string, LogLine[]>>({});
  const [progress, setProgress] = useState<Record<string, ProgressEvent | undefined>>({});
  const [shuttingDown, setShuttingDown] = useState(false);
  const [metrics, setMetrics] = useState<MetricsSample[]>([]);
  const [playit, setPlayit] = useState<PlayitView | null>(null);

  const notify: Notify = useCallback((t) => {
    const id = ++toastSeq;
    setToasts((x) => [...x, { ...t, id }]);
    setTimeout(() => setToasts((x) => x.filter((y) => y.id !== id)), t.kind === 'error' ? 12000 : 5000);
  }, []);
  const notifyError: NotifyError = useCallback((e) => notify({ kind: 'error', ...errorText(e) }), [notify]);

  const refresh = useCallback(async () => {
    try {
      const list = await call<ServerView[]>('servers:list');
      setServers(list);
      setSelected((cur) => (cur === HOME || cur === SETTINGS || (cur && list.some((s) => s.id === cur)) ? cur : HOME));
      // La barre de progression disparaît quand l'opération est terminée.
      setProgress((p) => {
        const n = { ...p };
        for (const s of list) if (['stopped', 'running', 'crashed'].includes(s.status)) delete n[s.id];
        return n;
      });
    } catch (e) {
      notifyError(e);
    }
  }, [notifyError]);

  useEffect(() => {
    void call<AppInfo>('app:info').then(setInfo, notifyError);
    void call<MetricsSample[]>('metrics:history').then(setMetrics, () => undefined);
    void call<PlayitView>('playit:state').then(setPlayit, () => undefined);
    void refresh();
    const offs = [
      on('servers:changed', () => void refresh()),
      on<LogLine[]>('server:lines', (lines) =>
        setLogs((cur) => {
          const next = { ...cur };
          for (const l of lines) {
            const arr = (next[l.serverId] = [...(next[l.serverId] ?? []), l]);
            if (arr.length > 3000) arr.splice(0, arr.length - 3000);
          }
          return next;
        }),
      ),
      on<ProgressEvent>('server:progress', (p) => setProgress((cur) => ({ ...cur, [p.serverId]: p }))),
      on('app:shutdown', () => setShuttingDown(true)),
      on<PlayitView>('playit:changed', setPlayit),
      on<MetricsSample>('metrics:sample', (m) => setMetrics((cur) => [...cur.slice(-149), m])),
    ];
    return () => offs.forEach((f) => f());
  }, [refresh, notifyError]);

  const current = servers.find((s) => s.id === selected) ?? null;
  const reloadInfo = () => void call<AppInfo>('app:info').then(setInfo, notifyError);

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-block" aria-hidden="true" />{t('LocalChunk')}</div>
        <div className="list">
          <div className={`item nav ${selected === HOME ? 'active' : ''}`} onClick={() => setSelected(HOME)} role="button" tabIndex={0} onKeyDown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLElement).click()}>
            <div className="grow">{t('Accueil')}</div>
          </div>
          <div className="sep">{t('Mes serveurs')}</div>
          {servers.length === 0 && <div className="muted small" style={{ padding: 10 }}>{t('Aucun serveur pour l\'instant.')}</div>}
          {servers.map((s) => (
            <div key={s.id} className={`item ${s.id === selected ? 'active' : ''}`} onClick={() => setSelected(s.id)} title={statusLabel(s.status)} role="button" tabIndex={0} onKeyDown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLElement).click()}>
              <span className={dotClass(s.status)} />
              <div className="grow" style={{ minWidth: 0 }}>
                <div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{s.name}</div>
                <div className="sub">
                  {SERVER_TYPE_INFO[s.type].label} {s.mcVersion}, {statusLabel(s.status).toLowerCase()}
                  {s.status === 'running' && s.players.length > 0 ? t(', {0} joueur(s)', s.players.length) : ''}
                </div>
              </div>
            </div>
          ))}
        </div>
        <div className="foot">
          <div style={{ marginBottom: 8 }}>
            <LanguagePicker compact invoke={(c, p) => call(c, p)} onError={notifyError} />
          </div>
          <div className={`item nav ${selected === SETTINGS ? 'active' : ''}`} onClick={() => setSelected(SETTINGS)} style={{ marginBottom: 8 }} role="button" tabIndex={0} onKeyDown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLElement).click()}>
            <div className="grow">{t('Paramètres')}</div>
          </div>
          <button className="primary" style={{ width: '100%' }} onClick={() => setWizard(true)}>{t('Nouveau serveur')}</button>
        </div>
      </aside>

      <main className="main">
        {info?.elevated && (
          <div className="alert error" style={{ margin: 16 }}>{t('L\'application tourne en administrateur : c\'est dangereux.')}<div className="hint">{t('Ferme-la et relance-la normalement.')}</div>
          </div>
        )}
        {selected === SETTINGS && info ? (
          <Suspense fallback={null}>
            <Settings info={info} playit={playit} onChanged={reloadInfo} notify={notify} notifyError={notifyError} />
          </Suspense>
        ) : current ? (
          <ServerPanel key={current.id} server={current} info={info} playit={playit} metrics={metrics} logs={logs[current.id] ?? []} progress={progress[current.id]} notify={notify} notifyError={notifyError} onSelect={setSelected} />
        ) : servers.length > 0 || selected === HOME ? (
          <Home metrics={metrics} servers={servers} onSelect={setSelected} onCreate={() => setWizard(true)} notifyError={notifyError} />
        ) : (
          <div className="content" style={{ display: 'flex' }}>
            <div className="empty">
              <h2 style={{ marginBottom: 10 }}>{t('Bienvenue')}</h2>
              <p>{t('Crée ton premier serveur Minecraft Java. Tout se fait ici, sans terminal.')}</p>
              <button className="primary" onClick={() => setWizard(true)}>{t('Créer un serveur')}</button>
            </div>
          </div>
        )}
      </main>

      {wizard && info && (
        <Suspense fallback={null}>
        <Wizard
          info={info}
          servers={servers}
          onClose={() => setWizard(false)}
          onCreated={(s) => {
            setWizard(false);
            setSelected(s.id);
            notify({ kind: 'info', message: t('Serveur « {0} » créé.', s.name) });
          }}
          notifyError={notifyError}
          progress={progress}
        />
        </Suspense>
      )}

      <div className="toasts">
        {toasts.map((t) => (
          <div key={t.id} className={`alert ${t.kind}`} onClick={() => setToasts((x) => x.filter((y) => y.id !== t.id))}>
            <div>{t.message}</div>
            {t.hint && <div className="hint">{t.hint}</div>}
          </div>
        ))}
      </div>

      {shuttingDown && (
        <div className="shutdown">
          <h2>{t('Arrêt propre des serveurs…')}</h2>
          <div className="muted">{t('Les mondes sont sauvegardés avant la fermeture. Ne coupe pas le PC.')}</div>
        </div>
      )}
    </div>
  );
}
