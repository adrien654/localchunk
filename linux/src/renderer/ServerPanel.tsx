import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react';
import type { AppInfo, BackupMeta, BackupVerifyResult, LogLine, MetricsSample, NetworkInfo, NetworkMode, P2PInfo, PlayitView, ProgressEvent, ServerView, StartResult } from '../shared/types';
import { LineChart } from './Chart';
import { Dialog } from './Dialog';
// onglets secondaires chargés à la demande (l'écran d'accueil s'affiche plus vite).
const panelTabs = () => import('./PanelTabs');
const phase3 = () => import('./Phase3Tabs');
const FilesTab = lazy(() => panelTabs().then((m) => ({ default: m.FilesTab })));
const PlayersTab = lazy(() => panelTabs().then((m) => ({ default: m.PlayersTab })));
const SettingsTab = lazy(() => panelTabs().then((m) => ({ default: m.SettingsTab })));
const AntiCheatTab = lazy(() => phase3().then((m) => ({ default: m.AntiCheatTab })));
const ContentTab = lazy(() => phase3().then((m) => ({ default: m.ContentTab })));
const DeploymentsCard = lazy(() => phase3().then((m) => ({ default: m.DeploymentsCard })));
const HybridTab = lazy(() => phase3().then((m) => ({ default: m.HybridTab })));
const ScheduleTab = lazy(() => phase3().then((m) => ({ default: m.ScheduleTab })));
const VanillaPluginsTab = lazy(() => phase3().then((m) => ({ default: m.VanillaPluginsTab })));
const DiscordCard = lazy(() => phase3().then((m) => ({ default: m.DiscordCard })));
const VersionCard = lazy(() => phase3().then((m) => ({ default: m.VersionCard })));
import { SERVER_TYPE_INFO } from '../shared/types';
import { call, errorText, fmtBytes, fmtDate, on } from './api';
import { statusLabel, type Notify, type NotifyError } from './App';
import { t, tj } from '../shared/i18n';

export function ProgressBar({ ratio }: { ratio: number | null }) {
  return (
    <div className={`progress ${ratio === null ? 'indet' : ''}`}>
      <div style={{ width: `${Math.round((ratio ?? 0) * 100)}%` }} />
    </div>
  );
}

function Confirm(props: { title: string; children: ReactNode; confirmLabel: string; danger?: boolean; disabled?: boolean; onConfirm: () => void; onCancel: () => void }) {
  return (
    <Dialog label={props.title} onClose={props.onCancel}>
        <h2 style={{ marginBottom: 12 }}>{props.title}</h2>
        {props.children}
        <div className="actions">
          <button className="ghost" onClick={props.onCancel}>{t('Annuler')}</button>
          <button className={props.danger ? 'danger' : 'primary'} disabled={props.disabled} onClick={props.onConfirm}>
            {props.confirmLabel}
          </button>
        </div>
    </Dialog>
  );
}

type Tab = 'overview' | 'console' | 'players' | 'content' | 'plugins' | 'anticheat' | 'world' | 'files' | 'settings' | 'schedule' | 'manage';

interface Props {
  server: ServerView;
  info: AppInfo | null;
  playit: PlayitView | null;
  metrics: MetricsSample[];
  logs: LogLine[];
  progress: ProgressEvent | undefined;
  notify: Notify;
  notifyError: NotifyError;
  onSelect: (id: string) => void;
}

export function ServerPanel(props: Props) {
  const { server: s } = props;
  const [tab, setTab] = useState<Tab>('overview');
  const [ramConfirm, setRamConfirm] = useState<string | null>(null);
  const unsaved = useRef(false); // fichier, réglages ou planning modifiés, pas encore enregistrés
  const running = s.status === 'running' || s.status === 'starting';
  const busy = ['installing', 'starting', 'stopping', 'backing-up', 'restoring'].includes(s.status);

  async function start(force = false) {
    try {
      const r = await call<StartResult>('server:start', { id: s.id, force });
      if (!r.ok && r.confirm) setRamConfirm(r.confirm);
    } catch (e) {
      props.notifyError(e);
    }
  }
  const act = (channel: 'server:stop' | 'server:restart' | 'server:killOrphan') => () => void call(channel, { id: s.id }).catch(props.notifyError);

  return (
    <>
      <div className="header">
        <div className="grow" style={{ minWidth: 0 }}>
          <div className="row">
            <h2 style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{s.name}</h2>
            <span className={`badge ${s.status === 'running' ? 'on' : s.status === 'crashed' ? 'warn' : ''}`}>{statusLabel(s.status)}</span>
          </div>
          <div className="meta">{tj('{0} {1}{2}, Java {3}, {4} Go de RAM, port {5}, {6}.{7}', SERVER_TYPE_INFO[s.type].label, s.mcVersion, s.loaderVersion ? ` (${s.loaderVersion})` : '', s.javaMajor, s.ramMb / 1024, s.port, NETWORK_LABEL[s.networkPending === 'lan-open' ? 'lan' : s.network], s.status === 'running' ? (s.players.length ? t(' Connectés : {0}.', s.players.join(', ')) : t(' Personne de connecté.')) : '')}</div>
        </div>
        <button className="primary" disabled={running || busy || !!s.orphanPid} onClick={() => void start()}>{t('Démarrer')}</button>
        <button disabled={!running || s.status === 'stopping'} onClick={act('server:stop')}>{t('Arrêter')}</button>
        <button disabled={s.status !== 'running'} onClick={act('server:restart')}>{t('Redémarrer')}</button>
      </div>

      {(s.securityAlerts ?? []).map((a) => (
        <div key={a.id} className="alert error" style={{ margin: '12px 20px 0' }}>
          <b>{t('Alerte de sécurité')}</b> ({fmtDate(a.at)}) : {a.message}
          {a.detail.length > 0 && <div className="hint">{a.detail.slice(0, 8).join(', ')}</div>}
          <div className="hint">
            {a.kind === 'new-op' && t('Un opérateur peut tout faire sur le serveur. Si tu ne l\'as pas ajouté toi-même, retire-le.')}
            {a.kind === 'content-changed' && t('Si tu n\'as pas ajouté ou modifié ces fichiers toi-même, restaure un backup (onglet Monde) : un mod ou plugin malveillant peut en modifier d\'autres.')}
            {a.kind === 'tampered' && t('Réinstalle la version depuis l\'onglet Gestion, ou restaure un backup. N\'accepte que si tu as remplacé ce fichier toi-même.')}
          </div>
          <div className="row" style={{ marginTop: 8 }}>
            {a.kind === 'new-op' && (
              <button className="danger" onClick={() => void call('security:resolve', { id: s.id, alertId: a.id, decision: 'revert' }).then(() => props.notify({ kind: 'info', message: t('Opérateur retiré.') }), props.notifyError)}>{t('Retirer cet opérateur')}</button>
            )}
            <button onClick={() => void call('security:resolve', { id: s.id, alertId: a.id, decision: 'trust' }).catch(props.notifyError)}>{a.kind === 'new-op' ? t('C\'est moi, c\'est normal') : t('C\'est moi : accepter')}</button>
          </div>
        </div>
      ))}
      {s.orphanPid && (
        <div className="alert warn" style={{ margin: '12px 20px 0' }}>{t('Ce serveur tourne encore en arrière-plan depuis une session précédente de l\'application (elle s\'est peut-être fermée brutalement).')}<div className="hint">{t('Tu peux forcer son arrêt : les modifications du monde depuis la dernière sauvegarde automatique (≈ 5 min) peuvent être perdues.')}</div>
          <button className="danger" style={{ marginTop: 8 }} onClick={act('server:killOrphan')}>{t('Forcer l\'arrêt')}</button>
        </div>
      )}
      {props.progress && busy && (
        <div style={{ padding: '10px 20px 0' }}>
          <div className="small muted">{props.progress.step}</div>
          <ProgressBar ratio={props.progress.ratio} />
        </div>
      )}

      <div className="tabs">
        {(
          [
            ['overview', t('Aperçu')],
            ['console', t('Console')],
            ['players', t('Joueurs')],
            ['content', s.type === 'fabric' || s.type === 'forge' || s.type === 'neoforge' ? t('Mods') : t('Plugins')],
            ...(s.type === 'fabric' || s.type === 'forge' || s.type === 'neoforge' ? [['plugins', t('Plugins')] as [Tab, string]] : []),
            ['anticheat', t('Anti-cheat')],
            ['world', t('Monde')],
            ['files', t('Fichiers')],
            ['settings', t('Réglages')],
            ['schedule', t('Planning')],
            ['manage', t('Gestion')],
          ] as [Tab, string][]
        ).map(([k, label]) => (
          <button key={k} className={tab === k ? 'active' : ''} onClick={() => {
            if (k === tab || (unsaved.current && !window.confirm(t('Fermer sans enregistrer les modifications ?')))) return;
            unsaved.current = false;
            setTab(k);
          }}>
            {label}
          </button>
        ))}
      </div>
      <div className="content">
        <Suspense fallback={<div className="muted">{t('Chargement…')}</div>}>
        {tab === 'overview' && (
          <>
            <OverviewTab {...props} />
            <DiscordCard key={JSON.stringify(s.discord ?? null)} {...props} />
          </>
        )}
        {tab === 'console' && <ConsoleTab {...props} />}
        {tab === 'players' && <PlayersTab {...props} />}
        {tab === 'content' && (s.type === 'vanilla' ? <VanillaPluginsTab {...props} /> : <ContentTab {...props} />)}
        {tab === 'plugins' && <HybridTab {...props} />}
        {tab === 'anticheat' && <AntiCheatTab {...props} />}
        {tab === 'world' && (
          <>
            <DeploymentsCard {...props} />
            <BackupsTab {...props} />
          </>
        )}
        {tab === 'schedule' && <ScheduleTab key={JSON.stringify(s.schedule ?? [])} {...props} unsaved={unsaved} />}
        {tab === 'files' && <FilesTab {...props} unsaved={unsaved} />}
        {tab === 'settings' && <SettingsTab {...props} unsaved={unsaved} />}

        {tab === 'manage' && <ManageTab {...props} />}
        </Suspense>
      </div>

      {ramConfirm && (
        <Confirm
          title={t('Mémoire insuffisante')}
          confirmLabel={t('Démarrer quand même')}
          danger
          onCancel={() => setRamConfirm(null)}
          onConfirm={() => {
            setRamConfirm(null);
            void start(true);
          }}
        >
          <p>{ramConfirm}</p>
        </Confirm>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
const NETWORK_LABEL: Record<NetworkMode, string> = {
  localhost: t('ce PC uniquement'),
  lan: t('Wi-Fi local'),
  playit: 'playit.gg',
  p2p: t('LocalChunk P2P (code)'),
};

function OverviewTab({ server: s, info, playit, metrics, notify, notifyError }: Props) {
  const [net, setNet] = useState<NetworkInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmOff, setConfirmOff] = useState(false);
  useEffect(() => {
    void call<NetworkInfo>('network:info').then(setNet, () => undefined);
  }, [s.network]);

  const points = metrics.map((m) => ({ t: m.t, cpu: m.servers[s.id]?.cpu ?? null, ram: m.servers[s.id] ? m.servers[s.id]!.ramMb / 1024 : null }));
  const addrs: { label: string; value: string }[] = [];
  if (s.network === 'localhost') addrs.push({ label: t('Depuis ce PC'), value: `localhost:${s.port}` });
  else if (s.network === 'p2p') addrs.push({ label: t('Pour toi, sur ce PC'), value: `127.0.0.1:${s.port}` });
  else {
    // Linux en mode Wi-Fi local : le serveur écoute sur une seule adresse privée, « localhost » ne répond pas.
    const single = s.network === 'lan' && /Linux/.test(navigator.userAgent);
    for (const ip of net?.privateIps.slice(0, single ? 1 : 2) ?? []) addrs.push({ label: t('Depuis ton Wi-Fi'), value: `${ip}:${s.port}` });
    if (!single) addrs.push({ label: t('Depuis ce PC'), value: `localhost:${s.port}` });
  }
  const publicNet = s.network === 'lan' && net && net.categories.length > 0 && !net.categories.some((c) => c !== 'Public');

  async function run(fn: () => Promise<unknown>, ok?: string) {
    setBusy(true);
    try {
      await fn();
      if (ok) notify({ kind: 'info', message: ok });
    } catch (e) {
      notifyError(e);
    } finally {
      setBusy(false);
    }
  }
  const running = s.status === 'running' || s.status === 'starting';

  return (
    <>
      <div className="grid2">
        <div className="card">
          <h3>{t('Connexion')}</h3>
          <label style={{ marginTop: 0 }}>{t('Qui peut rejoindre ?')}</label>
          <select
            value={s.network}
            disabled={busy}
            onChange={(e) => void run(() => call('servers:setNetwork', { id: s.id, mode: e.target.value }), running ? t('Mode de connexion changé : il s\'applique au prochain redémarrage.') : t('Mode de connexion changé.'))}
          >
            <option value="p2p">{t('LocalChunk P2P : amis n\'importe où (avec un code, sans serveur tiers)')}</option>
            <option value="lan">{t('Local : appareils de mon Wi-Fi (IP privée)')}</option>
            <option value="localhost">{t('Ce PC uniquement')}</option>
            {info?.platform === 'win32' && <option value="playit" disabled={!info?.settings.playitEnabled}>{tj('Local + playit.gg (amis hors de mon Wi-Fi){0}', info?.settings.playitEnabled ? '' : t(' (à activer dans les Paramètres)'))}</option>}
          </select>
          {s.networkPending && (
            <div className="alert warn" style={{ marginTop: 8 }}>
              {s.networkPending === 'lan-open' ? t('Toujours accessible depuis ton réseau local : ce serveur a démarré en mode Wi-Fi local. Redémarre-le pour appliquer le nouveau mode.') : t('Redémarre le serveur pour appliquer les changements.')}
            </div>
          )}
          <label>{t('Adresse à donner aux joueurs')}</label>
          {addrs.map((a) => (
            <div key={a.value} className="row" style={{ marginBottom: 6 }}>
              <span className="addr grow">{a.value}</span>
              <span className="muted small" style={{ width: 110 }}>
                {a.label}
              </span>
              <button onClick={() => void call('app:copy', { text: a.value }).then(() => notify({ kind: 'info', message: t('Adresse copiée : {0}', a.value) }), notifyError)}>{t('Copier')}</button>
            </div>
          ))}
          {s.network === 'playit' && <PlayitBlock server={s} playit={playit} notify={notify} notifyError={notifyError} />}
          {s.network === 'p2p' && <P2PBlock server={s} notify={notify} notifyError={notifyError} />}
          {s.network === 'lan' && net && net.privateIps.length === 0 && <div className="alert warn">{t('Aucune connexion Wi-Fi ou Ethernet détectée.')}</div>}
          {publicNet && (
            <div className="alert warn" style={{ marginTop: 8 }}>{t('Ton réseau Windows est réglé sur « Public » : les autres appareils ne pourront pas se connecter.')}<div className="hint">{t('Si tu es chez toi, passe ce réseau en « Privé » (Paramètres Windows › Réseau et Internet › Wi-Fi › ton réseau). Ne le fais pas sur un Wi-Fi public.')}</div>
            </div>
          )}
          <div className="small" style={{ marginTop: 8 }}>
            <b>{t('Pour rejoindre :')}</b> {s.network === 'p2p' ? <>{tj('tes amis ouvrent LocalChunk Client, entrent le code, puis rejoignent l\'adresse affichée par le client dans Minecraft Java {0}.', s.mcVersion)}</> : <>{tj('dans Minecraft Java {0}, Multijoueur › Ajouter un serveur › colle l\'adresse ci-dessus.', s.mcVersion)}</>}{s.whitelist ? t(' Le joueur doit d\'abord être dans la whitelist (onglet Joueurs).') : ''}
            {(s.type === 'fabric' || s.type === 'forge' || s.type === 'neoforge') && t(' Serveur moddé : les joueurs doivent avoir le même loader et les mods marqués « à installer aussi chez les joueurs ».')}
          </div>
          {s.network === 'lan' && (
            <div className="muted small" style={{ marginTop: 6 }}>
              {info?.platform === 'win32' ? t('Au premier démarrage, Windows te demande l\'autorisation (administrateur) de créer une règle de pare-feu limitée à ce serveur, ce port et aux réseaux privés.') : t('Si un pare-feu est actif sur ce PC (ufw, firewalld), autorise le port TCP {0} pour ton réseau local uniquement. Le mode LocalChunk P2P n\'en a pas besoin.', s.port)}
            </div>
          )}
        </div>

        <div className="card">
          <h3>{t('Accès')}</h3>
          <label className="switch">
            <input
              type="checkbox"
              checked={s.whitelist}
              disabled={busy || (s.network === 'playit' && s.whitelist)}
              onChange={(e) => (e.target.checked ? void run(() => call('servers:setWhitelist', { id: s.id, enabled: true }), t('Whitelist activée.')) : setConfirmOff(true))}
            />{t('Whitelist (liste des joueurs autorisés)')}</label>
          <div className="muted small" style={{ margin: '6px 0 12px' }}>
            {s.network === 'playit' && s.whitelist ? t('Obligatoire en mode playit (serveur ouvert sur Internet). Ajoute les joueurs dans l\'onglet Joueurs.') : s.whitelist ? t('Seuls les joueurs ajoutés peuvent entrer. Ajoute-les dans l\'onglet Joueurs (même serveur éteint).') : t('Désactivée : n\'importe quel joueur qui connaît l\'adresse peut entrer.')}
          </div>
          <div>
            <b>{s.status === 'running' ? s.players.length : 0}</b>{' '}{tj('joueur(s) connecté(s){0}', s.status === 'running' && s.players.length > 0 ? ` : ${s.players.join(', ')}` : '')}</div>
          {(s.pendingWhitelist ?? []).length > 0 && <div className="muted small" style={{ marginTop: 6 }}>{t('Ajoutés à la whitelist au prochain démarrage :')}{' '}{s.pendingWhitelist!.join(', ')}</div>}
          <BackupAge server={s} notify={notify} notifyError={notifyError} />
        </div>
      </div>
      {s.extraPorts.length > 0 && (
        <div className="alert warn">
          <b>{t('Ce serveur ouvre d\'autres ports que celui de Minecraft :')}</b>{' '}
          {s.extraPorts.map((p) => `${p.proto} ${p.port}${p.address === '127.0.0.1' || p.address === '::1' ? t(' (ce PC uniquement)') : ''}`).join(', ')}.
          <div className="hint">{t('C\'est souvent un plugin ou un mod (carte web, chat vocal, statistiques). Ces ports ne sont PAS ouverts dans le pare-feu ni dans playit : personne d\'autre ne peut les joindre tant que tu ne le décides pas. Vérifie que tu sais quel plugin les ouvre.')}</div>
        </div>
      )}

      <div className="grid2">
        <div className="card">
          <LineChart label={t('CPU utilisé par ce serveur (% du PC)')} unit="%" max={100} color="#6fb3a0" points={points.map((p) => ({ t: p.t, v: p.cpu }))} />
        </div>
        <div className="card">
          <LineChart label={t('RAM utilisée par ce serveur (sur {0} Go attribués)', s.ramMb / 1024)} unit={t('Go')} max={Math.max(1, Math.ceil((s.ramMb / 1024) * 1.15))} color="#d8b25a" points={points.map((p) => ({ t: p.t, v: p.ram }))} valueText={points.length && points[points.length - 1]!.ram !== null ? `${points[points.length - 1]!.ram!.toFixed(1)} ${t('Go')}` : '—'} />
        </div>
      </div>

      {confirmOff && (
        <Confirm
          title={t('Désactiver la whitelist ?')}
          confirmLabel={t('Désactiver')}
          danger
          onCancel={() => setConfirmOff(false)}
          onConfirm={() => {
            setConfirmOff(false);
            void run(() => call('servers:setWhitelist', { id: s.id, enabled: false }), t('Whitelist désactivée.'));
          }}
        >
          <p>{t('Tout joueur qui connaît l\'adresse du serveur pourra entrer et modifier ton monde.')}</p>
          <p className="muted">
            {s.network === 'localhost' && s.networkPending !== 'lan-open' ? t('Le serveur est accessible uniquement depuis ce PC : le risque est très faible.') : t('Le serveur est accessible depuis ton Wi-Fi : le risque reste limité aux appareils de ton réseau.')}
          </p>
        </Confirm>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// LocalChunk P2P — code et invités connectés.
function P2PBlock({ server: s, notify, notifyError }: { server: ServerView; notify: Notify; notifyError: NotifyError }) {
  const [p, setP] = useState<P2PInfo | null>(null);
  const [confirmNew, setConfirmNew] = useState(false);
  const [afterBan, setAfterBan] = useState(false);
  const load = () => call<P2PInfo>('p2p:info', { id: s.id }).then(setP, notifyError);
  useEffect(() => {
    void load();
    return on<string>('p2p:changed', (id) => id === s.id && void load());
  }, [s.id, s.status]);
  if (!p) return null;
  const copy = (text: string, what: string) => void call('app:copy', { text }).then(() => notify({ kind: 'info', message: t('{0} copié.', what) }), notifyError);
  const act = (fn: () => Promise<unknown>, ok?: string) => void fn().then(() => (ok ? notify({ kind: 'info', message: ok }) : undefined), notifyError).then(load);
  return (
    <div className="p2p">
      <div className="row" style={{ marginTop: 10 }}>
        <span className={`badge ${p.online ? 'on' : p.starting ? 'warn' : ''}`}>{p.online ? (p.accepting ? t('En ligne') : t('Fermé aux nouveaux')) : p.starting ? t('Connexion au réseau…') : t('Hors ligne (démarre le serveur)')}</span>
        <span className="muted small grow">{t('Identité du serveur :')}{' '}{p.keyShort}</span>
      </div>
      <label>{t('Lien d\'invitation (conseillé)')}</label>
      <div className="row">
        <span className="muted small grow">{t('Le lien contient l\'identité de ton serveur : personne ne peut se faire passer pour lui. Envoie-le en message privé.')}</span>
        <button className="primary" onClick={() => copy(p.link, t('Lien'))}>{t('Copier le lien')}</button>
      </div>
      <label>{t('Code à donner à tes amis')}</label>
      <div className="row">
        <span className="code-big grow">{p.code}</span>
        <button onClick={() => copy(p.code, t('Code'))}>{t('Copier')}</button>
      </div>
      {!s.whitelist && <div className="alert warn small">{t('La whitelist est désactivée : toute personne qui obtient le code peut entrer. Réactive-la dans « Accès ».')}</div>}
      <div className="row" style={{ marginTop: 8 }}>
        <button onClick={() => setConfirmNew(true)}>{t('Nouveau code…')}</button>
        <label className="switch">
          <input type="checkbox" checked={p.accepting} onChange={(e) => act(() => call('p2p:accepting', { id: s.id, on: e.target.checked }))} />{t('Accepter de nouveaux joueurs')}</label>
      </div>
      {p.warning && <div className="alert warn small">{p.warning}</div>}
      {p.peers.length > 0 && (
        <>
          <label>{t('Appareils connectés en P2P')}</label>
          {p.peers.map((x) => (
            <div key={x.key} className="row small">
              <span className="grow">
                {x.name ?? t('Sans nom')} <span className="muted">({x.short})</span>
              </span>
              <button onClick={() => act(() => call('p2p:kick', { id: s.id, key: x.key }), t('Appareil déconnecté.'))}>{t('Déconnecter')}</button>
              <button className="danger" onClick={() => act(() => call('p2p:ban', { id: s.id, key: x.key, on: true }).then(() => setAfterBan(true)), t('Appareil banni.'))}>{t('Bannir')}</button>
            </div>
          ))}
        </>
      )}
      {p.banned.length > 0 && (
        <div className="small muted" style={{ marginTop: 6 }}>{tj('Appareils bannis :{0}', ' ')}{p.banned.map((b) => (
            <button key={b.key} className="link" onClick={() => act(() => call('p2p:ban', { id: s.id, key: b.key, on: false }), t('Appareil débanni.'))}>
              {b.short} ✕
            </button>
          ))}
        </div>
      )}
      <div className="muted small" style={{ marginTop: 6 }}>{t('Tes amis installent')}{' '}<b>{t('LocalChunk Client')}</b>{t(', collent le code, puis ajoutent l\'adresse affichée dans Minecraft. Connexion directe et chiffrée entre vos PC ; le réseau P2P public sert seulement à vous mettre en relation.')}</div>
      {afterBan && (
        <Confirm title={t('Créer aussi un nouveau code ?')} confirmLabel={t('Nouveau code')} onCancel={() => setAfterBan(false)} onConfirm={() => { setAfterBan(false); act(() => call('p2p:regenerate', { id: s.id }), t('Nouveau code créé : l\'ancien ne marche plus.')); }}>{t('L\'appareil est banni, mais cette personne connaît encore le code : elle pourrait revenir avec une autre identité. Un nouveau code l\'en empêche ; les joueurs connectés seront déconnectés et tu devras leur renvoyer le lien. Retire aussi son pseudo de la whitelist.')}</Confirm>
      )}
      {confirmNew && (
        <Confirm title={t('Générer un nouveau code ?')} confirmLabel={t('Nouveau code')} onCancel={() => setConfirmNew(false)} onConfirm={() => { setConfirmNew(false); act(() => call('p2p:regenerate', { id: s.id }), t('Nouveau code créé : l\'ancien ne marche plus.')); }}>{t('L\'ancien code ne fonctionnera plus, et les joueurs connectés en P2P seront déconnectés.')}</Confirm>
      )}
    </div>
  );
}

function PlayitBlock({ server: s, playit: p, notify, notifyError }: { server: ServerView; playit: PlayitView | null; notify: Notify; notifyError: NotifyError }) {
  if (!p) return null;
  const tunnel = p.tunnels.find((t) => t.port === s.port && !t.disabled);
  const disabled = p.tunnels.find((t) => t.port === s.port && t.disabled);
  if (!p.linked) return <div className="alert warn">{t('Aucun compte playit lié. Va dans Paramètres › playit.gg pour le lier.')}</div>;
  if (p.phase !== 'running') {
    return (
      <div className={`alert ${['blocked', 'error', 'invalid-secret', 'over-limit'].includes(p.phase) ? 'warn' : 'info'}`}>{tj('Tunnel playit : {0}', p.message ?? (s.status === 'running' ? t('connexion…') : t('il s\'ouvrira au démarrage du serveur.')))}</div>
    );
  }
  if (tunnel) {
    return (
      <div className="row" style={{ marginBottom: 6 }}>
        <span className="addr grow">{tunnel.address}</span>
        <span className="muted small" style={{ width: 110 }}>{t('Depuis Internet')}</span>
        <button onClick={() => void call('app:copy', { text: tunnel.address }).then(() => notify({ kind: 'info', message: t('Adresse copiée : {0}', tunnel.address) }), notifyError)}>{t('Copier')}</button>
      </div>
    );
  }
  return (
    <div className="alert info">
      {disabled ? <>{tj('Le tunnel de ce serveur est désactivé par playit{0}.', disabled.reason ? ` (${disabled.reason})` : '')}</> : <>{t('Aucun tunnel playit ne pointe encore vers ce serveur. Crée-le sur playit.gg (une seule fois) :')}</>}
      {!disabled && (
        <ol className="small" style={{ margin: '6px 0', paddingLeft: 18 }}>
          <li>{t('ouvre tes tunnels sur playit.gg (bouton ci-dessous) ;')}</li>
          <li>{t('ajoute un tunnel de type')}{' '}<b>{t('Minecraft Java')}</b>{t(', sur l\'agent')}{' '}<b>{t('LocalChunk')}</b> ;</li>
          <li>{t('adresse locale')}{' '}<b>127.0.0.1</b>{t(', port local')}{' '}<b>{s.port}</b> ;
          </li>
          <li>{t('reviens ici : l\'adresse publique s\'affiche toute seule.')}</li>
        </ol>
      )}
      <button style={{ marginTop: 6 }} onClick={() => void call('playit:openAccount').catch(notifyError)}>{t('Ouvrir playit.gg')}</button>
    </div>
  );
}

// ---------------------------------------------------------------------------
function ConsoleTab({ server: s, logs: liveLogs, notifyError }: Props) {
  const [history, setHistory] = useState<LogLine[]>([]);
  const [cmd, setCmd] = useState('');
  const past = useRef<string[]>([]);
  const pastIdx = useRef(-1);
  const out = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEffect(() => {
    void call<LogLine[]>('server:logs', { id: s.id }).then(setHistory, notifyError);
  }, [s.id, notifyError]);

  // Historique chargé à l'ouverture + lignes reçues en direct (sans doublons).
  const lastHist = history.length ? history[history.length - 1]!.t : 0;
  const lines = [...history, ...liveLogs.filter((l) => l.t > lastHist)];

  useEffect(() => {
    const el = out.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [lines.length]);

  async function send(e: React.FormEvent) {
    e.preventDefault();
    if (!cmd.trim()) return;
    try {
      await call('server:command', { id: s.id, command: cmd });
      past.current = [cmd, ...past.current.filter((c) => c !== cmd)].slice(0, 50);
      pastIdx.current = -1;
      setCmd('');
    } catch (err) {
      notifyError(err);
    }
  }

  return (
    <div className="console">
      <div
        className="out"
        ref={out}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {lines.length === 0 && <span className="muted">{t('La console est vide. Démarre le serveur pour voir ses messages ici.')}</span>}
        {lines.map((l, i) => (
          <div key={i} className={l.stream === 'app' ? 'app' : l.stream === 'err' || /\bERROR\b|Exception/.test(l.text) ? 'err' : /\bWARN\b/.test(l.text) ? 'warnl' : ''}>
            {l.text}
          </div>
        ))}
      </div>
      <form onSubmit={(e) => void send(e)}>
        <input
          value={cmd}
          maxLength={1000}
          onChange={(e) => setCmd(e.target.value)}
          onKeyDown={(e) => {
            // ↑ / ↓ : commandes précédentes
            if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
            e.preventDefault();
            const n = Math.max(-1, Math.min(past.current.length - 1, pastIdx.current + (e.key === 'ArrowUp' ? 1 : -1)));
            pastIdx.current = n;
            setCmd(n === -1 ? '' : past.current[n]!);
          }}
          placeholder={s.status === 'running' ? t('Commande (ex : list, whitelist add Pseudo, say Bonjour) (↑ et ↓ : commandes précédentes)') : t('Le serveur est éteint')}
          disabled={s.status !== 'running' && s.status !== 'starting'}
        />
        <button className="primary" disabled={s.status !== 'running' && s.status !== 'starting'}>{t('Envoyer')}</button>
      </form>
      {s.whitelist && <div className="muted small" style={{ marginTop: 6 }}>{t('Rappel : la whitelist est active. Pour te connecter, tape')}{' '}<code>{t('whitelist add TonPseudo')}</code>.
      </div>}
    </div>
  );
}

// ---------------------------------------------------------------------------
const KIND_LABEL: Record<BackupMeta['kind'], string> = {
  manual: t('Manuel'),
  'before-delete': t('Avant suppression'),
  'before-restore': t('Avant restauration'),
  'before-import': t('Avant import'),
  scheduled: t('Programmé'),
  deployment: t('Déploiement'),
};

function BackupsTab({ server: s, notify, notifyError }: Props) {
  const [list, setList] = useState<BackupMeta[] | null>(null);
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  const [restoreTarget, setRestoreTarget] = useState<BackupMeta | null>(null);
  const [parts, setParts] = useState<{ world: boolean; mods: boolean; configs: boolean }>({ world: true, mods: true, configs: true });
  const [deleteTarget, setDeleteTarget] = useState<BackupMeta | null>(null);
  const [checks, setChecks] = useState<Record<string, BackupVerifyResult | 'running'>>({});
  const [loadError, setLoadError] = useState<{ message: string; hint: string } | null>(null);

  const load = () =>
    call<BackupMeta[]>('backups:list', { id: s.id }).then(
      (l) => {
        setList(l);
        setLoadError(null);
      },
      (e) => setLoadError(errorText(e)),
    );
  useEffect(() => {
    void load();
  }, [s.id, s.status]);

  async function run(fn: () => Promise<unknown>, ok?: string) {
    setBusy(true);
    try {
      await fn();
      if (ok) notify({ kind: 'info', message: ok });
    } catch (e) {
      notifyError(e);
    } finally {
      setBusy(false);
      void load();
    }
  }

  async function verify(b: BackupMeta) {
    setChecks((c) => ({ ...c, [b.id]: 'running' }));
    try {
      const r = await call<BackupVerifyResult>('backups:verify', { id: s.id, backupId: b.id });
      setChecks((c) => ({ ...c, [b.id]: r }));
    } catch (e) {
      setChecks((c) => ({ ...c, [b.id]: { ok: false, message: errorText(e).message } }));
    }
  }

  const stopped = s.status === 'stopped' || s.status === 'crashed';

  return (
    <>
      <div className="card">
        <h3>{t('Nouveau backup')}</h3>
        <div className="row">
          <input className="grow" value={note} maxLength={500} onChange={(e) => setNote(e.target.value)} placeholder={t('Note personnelle (facultatif)')} />
          <button className="primary" disabled={busy || !['stopped', 'crashed', 'running'].includes(s.status)} onClick={() => void run(() => call('backups:create', { id: s.id, note }).then(() => setNote('')), t('Backup créé et vérifié.'))}>{t('Faire un backup maintenant')}</button>
        </div>
        <div className="muted small" style={{ marginTop: 6 }}>{t('Serveur allumé : le monde est sauvegardé proprement (save-off, save-all, copie, save-on) sans arrêter le jeu. Contenu : mondes, configs, whitelist, ops, bans, mods/plugins et version du serveur. Jamais de secret.')}</div>
      </div>

      {loadError && (
        <div className="alert error">
          {loadError.message}
          <div className="hint">{loadError.hint}</div>
        </div>
      )}

      <div className="card">
        <div className="row" style={{ marginBottom: 8 }}>
          <h3 className="grow" style={{ margin: 0 }}>{t('Historique')}</h3>
          <button className="ghost small" onClick={() => void call('backups:openFolder').catch(notifyError)}>{t('Ouvrir le dossier des backups')}</button>
        </div>
        {list && list.length === 0 && <div className="muted">{t('Aucun backup pour l\'instant.')}</div>}
        {list && list.length > 0 && (
          <table>
            <thead>
              <tr>
                <th>{t('Date')}</th>
                <th>{t('Type')}</th>
                <th>{t('Taille')}</th>
                <th>{t('Note')}</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {list.map((b) => {
                const c = checks[b.id];
                return (
                  <tr key={b.id}>
                    <td>
                      {fmtDate(b.createdAt)} {b.pinned && <span className="badge" title={t('Jamais supprimé automatiquement')}>{t('épinglé')}</span>}
                      <div className="muted small">
                        {b.server.mcVersion}
                        {b.hot ? t(', à chaud') : ''}
                      </div>
                    </td>
                    <td>{KIND_LABEL[b.kind]}</td>
                    <td>{fmtBytes(b.sizeBytes)}</td>
                    <td style={{ maxWidth: 220 }}>
                      {b.note || <span className="muted">—</span>}
                      {c && c !== 'running' && <div className="small" style={{ color: c.ok ? 'var(--accent)' : 'var(--danger)' }}>{c.message}</div>}
                    </td>
                    <td className="act">
                      <div className="row">
                        <button disabled={c === 'running'} onClick={() => void verify(b)}>
                          {c === 'running' ? t('Vérification…') : t('Vérifier')}
                        </button>
                        <button onClick={() => void run(() => call('backups:update', { id: s.id, backupId: b.id, note: b.note, pinned: !b.pinned }))}>{b.pinned ? t('Désépingler') : t('Épingler')}</button>
                        <button disabled={!stopped || busy} title={stopped ? '' : t('Arrête le serveur pour restaurer')} onClick={() => { setParts((b.scope ?? 'full') === 'configs' ? { world: false, mods: false, configs: true } : { world: true, mods: true, configs: true }); setRestoreTarget(b); }}>{t('Restaurer')}</button>
                        <button className="danger" disabled={b.pinned || busy} title={b.pinned ? t('Désépingle-le d\'abord') : ''} onClick={() => setDeleteTarget(b)}>{t('Supprimer')}</button>
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>

      {restoreTarget && (
        <Confirm
          title={t('Restaurer ce backup ?')}
          confirmLabel={t('Restaurer')}
          disabled={(restoreTarget.scope ?? 'full') === 'full' && !parts.world && !parts.mods && !parts.configs}
          onCancel={() => setRestoreTarget(null)}
          onConfirm={() => {
            const b = restoreTarget;
            setRestoreTarget(null);
            const all = parts.world && parts.mods && parts.configs && (b.scope ?? 'full') === 'full';
            const chosen = (Object.keys(parts) as ('world' | 'mods' | 'configs')[]).filter((k) => parts[k]);
            void run(
              () => (all ? call('backups:restore', { id: s.id, backupId: b.id }) : call('backups:restorePartial', { id: s.id, backupId: b.id, parts: chosen })),
              all ? t('Backup restauré. L\'état précédent a été sauvegardé (« Avant restauration »).') : t('Restauration partielle effectuée.'),
            );
          }}
        >
          <p>{t('Le serveur va revenir à l\'état du')}{' '}<b>{fmtDate(restoreTarget.createdAt)}</b>{' '}{tj('(Minecraft {0}).', restoreTarget.server.mcVersion)}</p>
          <label style={{ marginTop: 0 }}>{t('Que restaurer ?')}</label>
          {(restoreTarget.scope ?? 'full') === 'configs' ? (
            <p className="small">{t('Ce backup ne contient que les fichiers de configuration.')}</p>
          ) : (
            <div className="row" style={{ flexWrap: 'wrap', gap: 16 }}>
              {(
                [
                  ['world', t('Monde (Overworld, Nether, End)')],
                  ['mods', t('Mods / plugins et leurs données')],
                  ['configs', t('Configurations (whitelist, ops, bans…)')],
                ] as const
              ).map(([k, label]) => (
                <label key={k} className="switch small">
                  <input type="checkbox" checked={parts[k]} onChange={(e) => setParts({ ...parts, [k]: e.target.checked })} />
                  {label}
                </label>
              ))}
            </div>
          )}
          <p className="muted">{t('Avant de restaurer, un backup de l\'état actuel est fait automatiquement : tu pourras revenir en arrière. L\'archive est vérifiée fichier par fichier avant de remplacer quoi que ce soit.')}</p>
        </Confirm>
      )}
      {deleteTarget && (
        <Confirm
          title={t('Supprimer ce backup ?')}
          confirmLabel={t('Supprimer définitivement')}
          danger
          onCancel={() => setDeleteTarget(null)}
          onConfirm={() => {
            const b = deleteTarget;
            setDeleteTarget(null);
            void run(() => call('backups:delete', { id: s.id, backupId: b.id }), t('Backup supprimé.'));
          }}
        >
          <p>{t('Le backup du')}{' '}<b>{fmtDate(deleteTarget.createdAt)}</b>{' '}{tj('({0}) sera supprimé définitivement. Cette action est irréversible.', fmtBytes(deleteTarget.sizeBytes))}</p>
        </Confirm>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
function ManageTab({ server: s, info, notify, notifyError, onSelect }: Props) {
  const [name, setName] = useState(s.name);
  const [ramGb, setRamGb] = useState(s.ramMb / 1024);
  const [dupName, setDupName] = useState(t('{0} (copie)', s.name).slice(0, 40));
  const [deleting, setDeleting] = useState(false);
  const [confirmName, setConfirmName] = useState('');
  const [busy, setBusy] = useState(false);
  const [packWarn, setPackWarn] = useState(false);
  const stopped = s.status === 'stopped' || s.status === 'crashed';
  const maxRam = info ? Math.max(1, Math.floor((info.totalRamMb - info.reservedRamMb) / 1024)) : 8;

  async function run(fn: () => Promise<unknown>, ok: string) {
    setBusy(true);
    try {
      await fn();
      notify({ kind: 'info', message: ok });
    } catch (e) {
      // « cancel » = fenêtre de choix de fichier fermée sans rien choisir : pas une erreur.
      if (!(e instanceof Error && e.message === 'cancel')) notifyError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="card">
        <h3>{t('Renommer')}</h3>
        <div className="row">
          <input className="grow" value={name} maxLength={40} onChange={(e) => setName(e.target.value)} />
          <button disabled={busy || name.trim() === s.name || !name.trim()} onClick={() => void run(() => call('servers:rename', { id: s.id, name: name.trim() }), t('Serveur renommé.'))}>{t('Renommer')}</button>
        </div>
      </div>

      <div className="card">
        <h3>{t('Mémoire (RAM)')}</h3>
        <div className="row">
          <input className="grow" type="range" min={1} max={maxRam} value={ramGb} onChange={(e) => setRamGb(Number(e.target.value))} />
          <b style={{ width: 60 }}>{ramGb}{' '}{t('Go')}</b>
          <button disabled={busy || ramGb * 1024 === s.ramMb} onClick={() => void run(() => call('servers:setRam', { id: s.id, ramMb: ramGb * 1024 }), t('RAM modifiée. Elle s\'applique au prochain démarrage.'))}>{t('Appliquer')}</button>
        </div>
      </div>

      <div className="card">
        <h3>{t('Dupliquer')}</h3>
        <div className="row">
          <input className="grow" value={dupName} maxLength={40} onChange={(e) => setDupName(e.target.value)} />
          <button
            disabled={busy || !stopped || !dupName.trim()}
            title={stopped ? '' : t('Arrête le serveur pour le dupliquer')}
            onClick={() =>
              void run(async () => {
                const c = await call<ServerView>('servers:duplicate', { id: s.id, name: dupName.trim() });
                onSelect(c.id);
              }, t('Serveur dupliqué (avec son monde, sur un nouveau port).'))
            }
          >{t('Dupliquer')}</button>
        </div>
      </div>

      <VersionCard server={s} notify={notify} notifyError={notifyError} />

      <div className="card">
        <h3>{t('Importer')}</h3>
        <div className="muted small" style={{ marginBottom: 8 }}>{t('Serveur arrêté. Un backup complet est fait juste avant ; si l\'import se passe mal, restaure « Avant import » dans l\'onglet Monde. Les archives sont vérifiées (zip slip, zip bomb, liens) avant toute copie.')}</div>
        <div className="row" style={{ flexWrap: 'wrap' }}>
          <button disabled={busy || !stopped} onClick={() => void run(async () => {
            const level = await call<string | null>('import:map', { id: s.id });
            if (!level) throw new Error('cancel');
          }, t('Map importée.'))}>{t('Importer une map (.zip)…')}</button>
          <button disabled={busy || !stopped} onClick={() => setPackWarn(true)}>{t('Importer un server pack (.zip)…')}</button>
        </div>
      </div>

      <div className="card">
        <h3>{t('Dossier')}</h3>
        <div className="row">
          <code className="grow small muted" style={{ wordBreak: 'break-all' }}>
            {s.dir}
          </code>
          <button onClick={() => void call('server:openFolder', { id: s.id }).catch(notifyError)}>{t('Ouvrir le dossier')}</button>
        </div>
      </div>

      <div className="card" style={{ borderColor: '#5a2420' }}>
        <h3>{t('Supprimer le serveur')}</h3>
        <p className="muted small">{t('Un backup complet est fait juste avant (et épinglé), puis le dossier part dans la corbeille de Windows. Les backups existants sont conservés.')}</p>
        <button className="danger" disabled={busy || !stopped} title={stopped ? '' : t('Arrête le serveur pour le supprimer')} onClick={() => setDeleting(true)}>{t('Supprimer…')}</button>
      </div>

      {packWarn && (
        <Confirm
          title={t('Importer un server pack ?')}
          confirmLabel={t('Choisir le fichier…')}
          danger
          onCancel={() => setPackWarn(false)}
          onConfirm={() => {
            setPackWarn(false);
            void run(async () => {
              const r = await call<{ copied: number; skipped: string[] } | null>('import:pack', { id: s.id });
              if (!r) throw new Error('cancel');
            }, t('Server pack importé. Regarde la console pour le détail.'));
          }}
        >
          <p>
            <b>{t('Un server pack contient des mods ou plugins : c\'est du code qui s\'exécutera sur ton PC avec tes droits.')}</b>{' '}{t('Importe uniquement un pack venant d\'une source de confiance (par exemple la page officielle du modpack sur CurseForge ou Modrinth).')}</p>
          <p className="muted small">{tj('Ce qui est copié : mods, config, plugins, kubejs, defaultconfigs, resourcepacks, scripts… Jamais copiés : scripts de lancement (.bat, .sh), exécutables, jars du serveur, server.properties, eula. Le pack doit correspondre au type et à la version de ce serveur ({0} {1}).', SERVER_TYPE_INFO[s.type].label, s.mcVersion)}</p>
        </Confirm>
      )}
      {deleting && (
        <Confirm
          title={t('Supprimer « {0} » ?', s.name)}
          confirmLabel={t('Faire le backup puis supprimer')}
          danger
          disabled={confirmName !== s.name || busy}
          onCancel={() => {
            setDeleting(false);
            setConfirmName('');
          }}
          onConfirm={() => {
            setDeleting(false);
            void run(() => call('servers:delete', { id: s.id, confirmName }), t('Serveur supprimé. Son dernier état est gardé dans les backups (épinglé).'));
          }}
        >
          <p>{t('Pour confirmer, recopie le nom du serveur :')}</p>
          <input value={confirmName} onChange={(e) => setConfirmName(e.target.value)} placeholder={s.name} />
        </Confirm>
      )}
    </>
  );
}

/** Ancienneté du dernier backup complet, avec rappel s'il date de plus de 7 jours. */
function BackupAge({ server: s, notify, notifyError }: { server: ServerView; notify: Notify; notifyError: NotifyError }) {
  const [busy, setBusy] = useState(false);
  const days = s.lastBackupAt ? (Date.now() - Date.parse(s.lastBackupAt)) / 86_400_000 : null;
  const label = days === null ? t('jamais') : days < 1 ? t('aujourd\'hui') : t('il y a {0} jour(s)', Math.floor(days));
  const old = days === null || days > 7;
  return (
    <div className="small" style={{ marginTop: 10, color: old ? 'var(--warn)' : undefined }}>{t('Dernier backup :')}{' '}<b>{label}</b>
      {old && (
        <button
          style={{ marginLeft: 8 }}
          disabled={busy || !['stopped', 'crashed', 'running'].includes(s.status)}
          onClick={() => {
            setBusy(true);
            void call('backups:create', { id: s.id, note: '' })
              .then(() => notify({ kind: 'info', message: t('Backup créé et vérifié.') }), notifyError)
              .finally(() => setBusy(false));
          }}
        >
          {busy ? t('Backup…') : t('Faire un backup')}
        </button>
      )}
    </div>
  );
}
