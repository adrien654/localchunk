import { useEffect, useState, type ReactNode } from 'react';
import type { Protections, AntiCheatStatus, DeploymentRecord, HybridOption, InstallPlan, InstalledContent, ModrinthHit, ScheduleTask, ServerView, SideInfo, VersionOption } from '../shared/types';
import { SERVER_TYPE_INFO } from '../shared/types';
import { call, errorText, fmtBytes, fmtDate } from './api';
import type { Notify, NotifyError } from './App';

interface TabProps {
  server: ServerView;
  notify: Notify;
  notifyError: NotifyError;
}

function Modal(props: { title: string; children: ReactNode; confirm: string; danger?: boolean; disabled?: boolean; onConfirm: () => void; onCancel: () => void }) {
  return (
    <div className="overlay">
      <div className="modal">
        <h2 style={{ marginBottom: 12 }}>{props.title}</h2>
        {props.children}
        <div className="actions">
          <button className="ghost" onClick={props.onCancel}>
            Annuler
          </button>
          <button className={props.danger ? 'danger' : 'primary'} disabled={props.disabled} onClick={props.onConfirm}>
            {props.confirm}
          </button>
        </div>
      </div>
    </div>
  );
}

function useRunner(notify: Notify, notifyError: NotifyError) {
  const [busy, setBusy] = useState(false);
  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) notify({ kind: 'info', message: ok });
      return true;
    } catch (e) {
      notifyError(e);
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { busy, run };
}

const SIDE: Record<SideInfo, { label: string; cls: string }> = {
  server: { label: 'Serveur uniquement', cls: 'badge on' },
  both: { label: 'À installer aussi chez les joueurs', cls: 'badge warn' },
  optional: { label: 'Facultatif chez les joueurs', cls: 'badge' },
  unknown: { label: 'Côté joueurs : à vérifier', cls: 'badge warn' },
};

const stoppedOf = (s: ServerView) => s.status === 'stopped' || s.status === 'crashed';

/** Avertissement obligatoire avant d'installer un mod ou plugin (code exécuté sur le PC). */
function confirmCode(name: string, extra = ''): boolean {
  return window.confirm(`Installer ${name} ?\n\nC'est du code qui va s'exécuter sur ton PC, avec tes droits. Il vient de Modrinth et son empreinte SHA-512 est vérifiée, mais son contenu ne peut pas être inspecté.${extra ? `\n\n${extra}` : ''}\n\nUn backup complet est fait avant l'installation.`);
}

// ---------------------------------------------------------------------------
// Mods / Plugins
// ---------------------------------------------------------------------------
export function ContentTab({ server: s, notify, notifyError, kind }: TabProps & { kind?: 'mod' | 'plugin' }) {
  const plugin = kind ? kind === 'plugin' : s.type === 'paper' || s.type === 'purpur';
  const word = plugin ? 'plugin' : 'mod';
  const [installed, setInstalled] = useState<InstalledContent[] | null>(null);
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<{ hits: ModrinthHit[]; total: number } | null>(null);
  const [offset, setOffset] = useState(0);
  const [plan, setPlan] = useState<InstallPlan | null>(null);
  const [confirmRemove, setConfirmRemove] = useState<InstalledContent | null>(null);
  const [searchError, setSearchError] = useState<string | null>(null);
  const { busy, run } = useRunner(notify, notifyError);
  const stopped = stoppedOf(s);

  const load = (updates: boolean) => call<InstalledContent[]>('content:list', { id: s.id, updates, kind }).then(setInstalled, notifyError);
  useEffect(() => {
    void load(true);
  }, [s.id]);
  const doSearch = (q: string, off: number) => {
    setSearchError(null);
    call<{ hits: ModrinthHit[]; total: number }>('content:search', { id: s.id, query: q, offset: off, kind }).then(
      (r) => {
        setResults(r);
        setOffset(off);
      },
      (e) => setSearchError(errorText(e).message),
    );
  };
  useEffect(() => {
    doSearch('', 0);
  }, [s.id]);

  return (
    <>
      {s.crashSuspects.length > 0 && (
        <div className="alert warn">
          <b>Le serveur a planté.</b> Cause probable d'après les logs :
          {s.crashSuspects.map((c) => (
            <div key={c.file} className="row" style={{ marginTop: 6 }}>
              <span className="grow">
                {c.label} <span className="muted small">(« {c.evidence} »)</span>
              </span>
              <button disabled={busy} onClick={() => void run(() => call('content:toggle', { id: s.id, file: c.file, enable: false, kind }).then(() => load(false)), `${c.label} désactivé. Redémarre le serveur.`)}>
                Désactiver
              </button>
            </div>
          ))}
        </div>
      )}
      {!stopped && <div className="alert info">Arrête le serveur pour ajouter, mettre à jour ou retirer des {word}s : un backup est fait automatiquement avant chaque changement.</div>}

      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>
            {plugin ? 'Plugins installés' : 'Mods installés'} ({installed?.length ?? '…'})
          </h3>
          <button className="ghost" onClick={() => void call('server:openFolder', { id: s.id }).catch(notifyError)}>
            Ouvrir le dossier
          </button>
          <button disabled={busy} onClick={() => void load(true)}>
            Vérifier les mises à jour
          </button>
        </div>
        {installed && installed.length === 0 && <div className="muted small" style={{ marginTop: 8 }}>Aucun {word} pour l'instant.</div>}
        {installed && installed.length > 0 && (
          <table style={{ marginTop: 8 }}>
            <tbody>
              {installed.map((i) => (
                <tr key={i.file}>
                  <td>
                    <b style={{ opacity: i.enabled ? 1 : 0.5 }}>{i.title ?? i.name ?? i.file}</b> {i.versionNumber && <span className="muted small">{i.versionNumber}</span>}
                    {!i.enabled && <span className="badge" style={{ marginLeft: 6 }}>désactivé</span>}
                    <div className="muted small">
                      {i.file}, {fmtBytes(i.size)}{!i.projectId && ', pas sur Modrinth (origine inconnue)'}
                    </div>
                  </td>
                  <td>
                    <span className={SIDE[i.side].cls}>{SIDE[i.side].label}</span>
                  </td>
                  <td className="act">
                    <div className="row">
                      {i.update && (
                        <button className="primary" disabled={busy || !stopped} onClick={() => void run(() => call('content:update', { id: s.id, file: i.file, kind }).then(() => load(true)), `${i.title} mis à jour.`)}>
                          Mettre à jour vers {i.update.versionNumber}
                          {i.update.versionType !== 'release' ? ` (${i.update.versionType})` : ''}
                        </button>
                      )}
                      <button disabled={busy || !stopped} onClick={() => void run(() => call('content:toggle', { id: s.id, file: i.file, enable: !i.enabled, kind }).then(() => load(false)), i.enabled ? 'Désactivé.' : 'Réactivé.')}>
                        {i.enabled ? 'Désactiver' : 'Activer'}
                      </button>
                      <button className="danger" disabled={busy || !stopped} onClick={() => setConfirmRemove(i)}>
                        Retirer
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      <div className="card">
        <h3>
          Ajouter un {word} (Modrinth, filtré pour {s.hybrid && plugin ? (s.hybrid.kind === 'youer' ? 'Youer (API Paper)' : 'Arclight (API Bukkit/Spigot)') : SERVER_TYPE_INFO[s.type].label} {s.mcVersion})
        </h3>
        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault();
            doSearch(query, 0);
          }}
        >
          <input className="grow" value={query} maxLength={100} onChange={(e) => setQuery(e.target.value)} placeholder={`Rechercher un ${word}…`} />
          <button className="primary">Rechercher</button>
        </form>
        {searchError && <div className="alert error" style={{ marginTop: 8 }}>{searchError}</div>}
        {results && (
          <>
            <div className="muted small" style={{ margin: '8px 0' }}>
              {results.total} résultat(s){query ? '' : ', les plus téléchargés d\'abord'}
            </div>
            {results.hits.map((h) => (
              <div key={h.id} className="row" style={{ padding: '8px 0', borderBottom: '1px solid var(--line)' }}>
                <div className="grow" style={{ minWidth: 0 }}>
                  <b>{h.title}</b> <span className="muted small">par {h.author}, {h.downloads.toLocaleString('fr-FR')} téléchargements</span>
                  <div className="muted small">{h.description}</div>
                </div>
                <span className={SIDE[h.side].cls}>{SIDE[h.side].label}</span>
                <button disabled={busy || !stopped} onClick={() => void call<InstallPlan>('content:plan', { id: s.id, projectId: h.id, kind }).then(setPlan, notifyError)}>
                  Installer…
                </button>
              </div>
            ))}
            <div className="row" style={{ marginTop: 8 }}>
              <button disabled={offset === 0} onClick={() => doSearch(query, Math.max(0, offset - 20))}>
                Précédents
              </button>
              <button disabled={offset + 20 >= results.total} onClick={() => doSearch(query, offset + 20)}>
                Suivants
              </button>
            </div>
          </>
        )}
      </div>

      {plan && (
        <Modal
          title={`Installer ${plan.main.title} ?`}
          confirm="Installer"
          danger={plan.main.versionType !== 'release'}
          disabled={plan.missingDeps.length > 0 || plan.conflicts.length > 0}
          onCancel={() => setPlan(null)}
          onConfirm={() => {
            const p = plan;
            setPlan(null);
            void run(() => call('content:install', { id: s.id, projectId: p.main.projectId, kind }).then(() => load(false)), `${p.main.title} installé. Démarre le serveur pour l'utiliser.`);
          }}
        >
          <div className="alert warn">
            <b>C'est du code qui va s'exécuter sur ton PC, avec tes droits.</b> Installe uniquement des {word}s populaires et maintenus, que tu connais.
          </div>
          <p>
            Version <b>{plan.main.versionNumber}</b>
            {plan.main.versionType !== 'release' && <b style={{ color: 'var(--warn)' }}>, version {plan.main.versionType === 'beta' ? 'bêta' : 'alpha'} (pas encore stable)</b>}, {fmtBytes(plan.main.size)}. Empreinte SHA-512 vérifiée au téléchargement.
          </p>
          <p>
            <span className={SIDE[plan.main.side].cls}>{SIDE[plan.main.side].label}</span>
            {plan.main.side === 'both' && <span className="small"> Tes amis devront installer le même {word} dans leur jeu pour se connecter.</span>}
          </p>
          {plan.deps.length > 0 && <p className="small">Installés aussi (dépendances requises) : {plan.deps.map((d) => `${d.title} ${d.versionNumber}`).join(', ')}.</p>}
          {plan.missingDeps.length > 0 && <div className="alert error small">Dépendances introuvables pour cette version : installation impossible.</div>}
          {plan.conflicts.length > 0 && <div className="alert error small">Incompatible avec : {plan.conflicts.join(', ')}.</div>}
          {plan.risks.length > 0 && (
            <div className="alert warn small">
              <b>Prudence :</b>
              <ul style={{ margin: '4px 0 0', paddingLeft: 18 }}>
                {plan.risks.map((r) => (
                  <li key={r}>{r}</li>
                ))}
              </ul>
            </div>
          )}
          {plan.main.downloads !== undefined && <p className="muted small">{plan.main.downloads.toLocaleString('fr-FR')} téléchargements{plan.main.updated ? `, mis à jour le ${fmtDate(plan.main.updated)}` : ''}.</p>}
        </Modal>
      )}
      {confirmRemove && (
        <Modal
          title={`Retirer ${confirmRemove.title ?? confirmRemove.file} ?`}
          confirm="Retirer"
          danger
          onCancel={() => setConfirmRemove(null)}
          onConfirm={() => {
            const i = confirmRemove;
            setConfirmRemove(null);
            void run(() => call('content:remove', { id: s.id, file: i.file, kind }).then(() => load(false)), 'Retiré.');
          }}
        >
          <p>Un backup complet est fait avant. {plugin ? 'Le dossier de données du plugin est conservé.' : 'Les objets ou blocs ajoutés par ce mod peuvent disparaître du monde.'}</p>
        </Modal>
      )}
    </>
  );
}

/** Onglet Plugins d'un serveur Vanilla : proposer de passer sur Paper. */
export function VanillaPluginsTab({ server: s, notify, notifyError }: TabProps) {
  const [confirm, setConfirm] = useState(false);
  const { busy, run } = useRunner(notify, notifyError);
  return (
    <div className="card">
      <h3>Activer les plugins</h3>
      <p>Le serveur Vanilla n'accepte pas de plugins. Pour en utiliser (et activer l'anti-cheat), passe-le sur <b>Paper</b> : même version de Minecraft, même monde, compatible avec les plugins Bukkit/Spigot/Paper.</p>
      <button className="primary" disabled={busy || !stoppedOf(s)} onClick={() => setConfirm(true)}>
        Passer sur Paper {s.mcVersion}…
      </button>
      {!stoppedOf(s) && <div className="muted small" style={{ marginTop: 6 }}>Arrête d'abord le serveur.</div>}
      {confirm && (
        <Modal
          title="Passer ce serveur sur Paper ?"
          confirm="Passer sur Paper"
          onCancel={() => setConfirm(false)}
          onConfirm={() => {
            setConfirm(false);
            void run(() => call('version:change', { id: s.id, type: 'paper', mc: s.mcVersion, loader: null }), 'Serveur passé sur Paper.');
          }}
        >
          <p>Un backup complet est fait avant. Au premier démarrage, Paper réorganise le monde (Nether et End dans des dossiers séparés) : c'est normal.</p>
        </Modal>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Anti-cheat
// ---------------------------------------------------------------------------
function Status({ ok, pending, label }: { ok: boolean; pending?: boolean; label?: string }) {
  if (ok) return <span className="badge on">{label ?? 'Actif (vérifié)'}</span>;
  if (pending) return <span className="badge warn">En attente de redémarrage</span>;
  return <span className="badge">Inactif</span>;
}

// protections à cocher, état toujours relu depuis les fichiers du serveur.
function ProtectionsCard({ server: s, notify, notifyError }: TabProps) {
  const [p, setP] = useState<Protections | null>(null);
  const { busy, run } = useRunner(notify, notifyError);
  const load = () => call<Protections>('ac:protections', { id: s.id }).then(setP, notifyError);
  useEffect(() => {
    void load();
  }, [s.id, s.status]);
  if (!p) return null;
  const set = (patch: Partial<Protections>) => setP({ ...p, ...patch });
  const Box = ({ k, label, hint }: { k: 'antiFly' | 'secureChat' | 'hideOnlinePlayers' | 'itemObfuscation' | 'packetLimiter' | 'antiSeedCracking'; label: string; hint: string }) =>
    p[k] === null ? null : (
      <label className="check">
        <input type="checkbox" checked={!!p[k]} onChange={(e) => set({ [k]: e.target.checked })} />
        <span>
          <b>{label}</b> <span className="small muted">— {hint}</span>
        </span>
      </label>
    );
  return (
    <div className="card">
      <h3>Protections (décochables)</h3>
      <label className="check">
        <input type="checkbox" checked={p.antiAfk.enabled} onChange={(e) => set({ antiAfk: { ...p.antiAfk, enabled: e.target.checked } })} />
        <span>
          <b>Anti-AFK</b> <span className="small muted">— expulse un joueur inactif après</span>{' '}
          <input type="number" min={1} max={1440} value={p.antiAfk.minutes} style={{ width: 70 }} disabled={!p.antiAfk.enabled} onChange={(e) => set({ antiAfk: { ...p.antiAfk, minutes: Math.max(1, Math.min(1440, Number(e.target.value) || 1)) } })} /> min
        </span>
      </label>
      <Box k="antiFly" label="Anti-vol (fly)" hint="expulse un joueur qui vole sans y être autorisé (à décocher pour les mods de jetpack)" />
      <Box k="secureChat" label="Chat signé obligatoire" hint="empêche l'usurpation de messages" />
      <Box k="hideOnlinePlayers" label="Cacher la liste des joueurs" hint="les scanners de serveurs ne voient pas qui est connecté" />
      <Box k="packetLimiter" label="Limiteur de paquets" hint="bloque le spam de paquets (crash, macros) — Paper" />
      <Box k="itemObfuscation" label="Masquage des objets" hint="cache enchantements/durabilité des objets des autres joueurs (anti-ESP) — Paper" />
      <Box k="antiSeedCracking" label="Anti-seed-cracking" hint="structures placées avec des seeds aléatoires (nouveaux chunks seulement) — Paper" />
      {p.paperConfigReady === false && p.packetLimiter === null && <div className="small muted">Les options Paper apparaîtront après un premier démarrage du serveur.</div>}
      <div className="row" style={{ marginTop: 8 }}>
        <button className="primary" disabled={busy} onClick={() => void run(() => call('ac:setProtections', { id: s.id, p }), 'Protections enregistrées (appliquées au prochain démarrage).').then(() => load())}>
          Enregistrer
        </button>
      </div>
    </div>
  );
}

export function AntiCheatTab({ server: s, notify, notifyError }: TabProps) {
  const [st, setSt] = useState<AntiCheatStatus | null>(null);
  const [threshold, setThreshold] = useState(50);
  const [grimMode, setGrimMode] = useState<'alert' | 'kick' | 'ban'>('alert');
  const [confirmBan, setConfirmBan] = useState(false);
  const [coUser, setCoUser] = useState('');
  const [coTime, setCoTime] = useState('1h');
  const [coOut, setCoOut] = useState<string[] | null>(null);
  const [confirmRollback, setConfirmRollback] = useState(false);
  const { busy, run } = useRunner(notify, notifyError);
  const stopped = stoppedOf(s);

  const load = () => call<AntiCheatStatus>('ac:status', { id: s.id }).then(setSt, notifyError);
  useEffect(() => {
    void load();
  }, [s.id, s.status]);
  const act = (fn: () => Promise<unknown>, ok: string) => void run(fn, ok).then(() => load());
  if (!st) return <div className="muted">Chargement…</div>;
  const warnings = st.warnings.map((w) => (
    <div key={w} className="alert warn small">
      {w}
    </div>
  ));
  if (!st.supported) {
    return (
      <>
        <ProtectionsCard server={s} notify={notify} notifyError={notifyError} />
        <div className="alert info">{st.reason}</div>
        {warnings}
        {st.alternatives.map((a) => (
          <div key={a.id} className="card">
            <div className="row">
              <h3 className="grow" style={{ margin: 0 }}>
                {a.label}
              </h3>
              {a.installed && <span className="badge on">Installé</span>}
            </div>
            <p className="small muted">{a.description}</p>
            {a.id === 'hybrid' ? (
              <div className="muted small">Va dans l'onglet Plugins de ce serveur.</div>
            ) : (
              !a.installed && (
                <button disabled={busy || !stopped} onClick={() => confirmCode(a.label, a.id === 'grim-fabric' ? 'Version alpha : pas encore stable.' : '') && act(() => call('ac:installAlt', { id: s.id, which: a.id }), `${a.label} installé : démarre le serveur.`)}>
                  Installer…
                </button>
              )
            )}
          </div>
        ))}
      </>
    );
  }

  const xrayMode = st.xray.overworld ?? 0;

  return (
    <>
      <ProtectionsCard server={s} notify={notify} notifyError={notifyError} />
      {warnings}
      {st.xrayAvailable && (
      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>
            Anti-xray (intégré à Paper)
          </h3>
          <Status ok={st.xray.active} pending={st.xray.pendingRestart} label={`Actif (vérifié), mode ${xrayMode}`} />
        </div>
        {st.xray.needsFirstStart ? (
          <div className="alert info small">Démarre le serveur une première fois (puis arrête-le) : Paper crée alors les fichiers de configuration du monde.</div>
        ) : (
          <div className="row" style={{ flexWrap: 'wrap' }}>
            <button className={xrayMode === 1 ? 'primary' : ''} disabled={busy || !stopped} onClick={() => act(() => call('ac:xray', { id: s.id, mode: 1 }), 'Anti-xray mode 1 configuré : redémarre le serveur.')}>
              Mode 1, léger (recommandé)
            </button>
            <button className={xrayMode === 2 ? 'primary' : ''} disabled={busy || !stopped} onClick={() => act(() => call('ac:xray', { id: s.id, mode: 2 }), 'Anti-xray mode 2 configuré : redémarre le serveur.')}>
              Mode 2, renforcé
            </button>
            <button disabled={busy || !stopped || xrayMode === 0} onClick={() => act(() => call('ac:xray', { id: s.id, mode: 0 }), 'Anti-xray désactivé.')}>
              Désactiver
            </button>
          </div>
        )}
        <div className="muted small" style={{ marginTop: 6 }}>
          Le mode 2 est plus efficace mais consomme plus de CPU. {!stopped && 'Arrête le serveur pour changer ce réglage.'}
        </div>
      </div>
      )}

      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>
            GrimAC (vol, vitesse, killaura, portée)
          </h3>
          <Status ok={st.grim.active} pending={st.grim.installed && st.grim.pendingRestart} />
        </div>
        {!st.grim.installed ? (
          <>
            <button className="primary" disabled={busy || !stopped} onClick={() => confirmCode('GrimAC') && act(() => call('ac:installGrim', { id: s.id }), 'GrimAC installé : démarre le serveur.')}>
              Installer GrimAC
            </button>
          </>
        ) : (
          <>
            <div className="small" style={{ margin: '6px 0' }}>
              Plugin {st.grim.loaded === true ? 'chargé au dernier démarrage' : st.grim.loaded === false ? <b style={{ color: 'var(--danger)' }}>pas chargé au dernier démarrage (regarde la console)</b> : 'pas encore démarré'}. Sanctions actuelles :{' '}
              <b>{st.grim.mode === 'alert' ? 'alertes uniquement' : st.grim.mode === 'kick' ? 'expulsion automatique' : st.grim.mode === 'ban' ? 'bannissement automatique' : 'inconnues'}</b>
            </div>
            {!st.grim.configExists ? (
              <div className="alert info small">Démarre le serveur une fois : GrimAC crée alors sa configuration, que tu pourras régler ici.</div>
            ) : (
              <div className="row" style={{ flexWrap: 'wrap' }}>
                <select value={grimMode} onChange={(e) => setGrimMode(e.target.value as 'alert' | 'kick' | 'ban')} style={{ width: 290 }}>
                  <option value="alert">Alertes uniquement (recommandé)</option>
                  <option value="kick">Expulser automatiquement</option>
                  <option value="ban">Bannir automatiquement</option>
                </select>
                {grimMode !== 'alert' && (
                  <>
                    <span className="small">à partir de</span>
                    <input type="number" min={5} max={1000} value={threshold} onChange={(e) => setThreshold(Number(e.target.value))} style={{ width: 90 }} />
                    <span className="small">alertes</span>
                  </>
                )}
                <button disabled={busy || !stopped} onClick={() => (grimMode === 'ban' ? setConfirmBan(true) : act(() => call('ac:grimMode', { id: s.id, mode: grimMode, threshold }), 'Sanctions GrimAC enregistrées : redémarre le serveur.'))}>
                  Appliquer
                </button>
              </div>
            )}
          </>
        )}
      </div>

      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>
            Journal des alertes ({st.alerts.length})
          </h3>
          {st.alerts.length > 0 && (
            <button className="ghost" onClick={() => act(() => call('ac:clearAlerts', { id: s.id }), 'Journal vidé.')}>
              Vider
            </button>
          )}
        </div>
        {st.alerts.length === 0 && <div className="muted small">Aucune alerte.</div>}
        {st.alerts.length > 0 && (
          <table>
            <tbody>
              {st.alerts.slice(0, 100).map((a, i) => (
                <tr key={i}>
                  <td className="muted small">{fmtDate(a.at)}</td>
                  <td>
                    <b>{a.player}</b>
                  </td>
                  <td>{a.check}</td>
                  <td className="act">
                    <div className="row">
                      <button disabled={busy || s.status !== 'running'} onClick={() => void run(() => call('players:action', { id: s.id, action: 'kick', name: a.player, reason: `Triche suspectée (${a.check})` }), `${a.player} expulsé.`)}>
                        Kick
                      </button>
                      <button className="danger" disabled={busy || s.status !== 'running'} onClick={() => void run(() => call('players:action', { id: s.id, action: 'ban', name: a.player, reason: `Triche (${a.check})` }), `${a.player} banni.`)}>
                        Ban
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>
            CoreProtect (historique des blocs et retour arrière)
          </h3>
          <Status ok={st.coreprotect.active} pending={st.coreprotect.installed && !st.coreprotect.active} label="Actif (chargé au dernier démarrage)" />
        </div>
        {!st.coreprotect.installed ? (
          <>
            <button className="primary" disabled={busy || !stopped} onClick={() => confirmCode('CoreProtect') && act(() => call('ac:installCoreProtect', { id: s.id }), 'CoreProtect installé : démarre le serveur.')}>
              Installer CoreProtect
            </button>
          </>
        ) : (
          <>
            <div className="row" style={{ flexWrap: 'wrap', marginTop: 6 }}>
              <input value={coUser} maxLength={16} onChange={(e) => setCoUser(e.target.value.trim())} placeholder="Pseudo du joueur" style={{ width: 200 }} />
              <select value={coTime} onChange={(e) => setCoTime(e.target.value)} style={{ width: 160 }}>
                {['30m', '1h', '6h', '1d', '3d', '1w'].map((t) => (
                  <option key={t} value={t}>
                    {`dernières ${t.replace('m', ' min').replace('h', ' h').replace('d', ' j').replace('w', ' sem.')}`}
                  </option>
                ))}
              </select>
              <button disabled={busy || s.status !== 'running' || !/^[A-Za-z0-9_]{3,16}$/.test(coUser)} onClick={() => void call<string[]>('ac:co', { id: s.id, action: 'lookup', user: coUser, time: coTime }).then(setCoOut, notifyError)}>
                Voir l'historique
              </button>
              <button className="danger" disabled={busy || s.status !== 'running' || !/^[A-Za-z0-9_]{3,16}$/.test(coUser)} onClick={() => setConfirmRollback(true)}>
                Annuler ses modifications…
              </button>
            </div>
            {s.status !== 'running' && <div className="muted small" style={{ marginTop: 6 }}>Le serveur doit être allumé.</div>}
            {coOut && <div className="console" style={{ height: 220, marginTop: 8 }}><div className="out">{coOut.length ? coOut.map((l, i) => <div key={i}>{l}</div>) : 'Aucune réponse.'}</div></div>}
          </>
        )}
      </div>

      {confirmBan && (
        <Modal
          title="Bannissement automatique ?"
          confirm="Activer le ban automatique"
          danger
          onCancel={() => setConfirmBan(false)}
          onConfirm={() => {
            setConfirmBan(false);
            act(() => call('ac:grimMode', { id: s.id, mode: 'ban', threshold }), 'Ban automatique activé : redémarre le serveur.');
          }}
        >
          <p>Un anti-cheat peut se tromper (faux positifs avec une mauvaise connexion ou certains mods côté joueur). Un joueur innocent pourrait être banni sans que tu sois là. Les alertes seules sont recommandées.</p>
        </Modal>
      )}
      {confirmRollback && (
        <Modal
          title={`Annuler les modifications de ${coUser} ?`}
          confirm="Annuler ses modifications"
          danger
          onCancel={() => setConfirmRollback(false)}
          onConfirm={() => {
            setConfirmRollback(false);
            void call<string[]>('ac:co', { id: s.id, action: 'rollback', user: coUser, time: coTime }).then(setCoOut, notifyError);
          }}
        >
          <p>Tous les blocs posés ou cassés par {coUser} pendant cette période, partout dans le monde, seront remis comme avant.</p>
        </Modal>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------
// Historique des déploiements (onglet Monde)
// ---------------------------------------------------------------------------
const KIND_LABEL: Record<DeploymentRecord['kind'], string> = {
  creation: 'Création',
  version: 'Version',
  'mod-add': 'Ajout',
  'mod-update': 'Mise à jour',
  'mod-remove': 'Suppression',
  'mod-toggle': 'Activation',
  pack: 'Server pack',
  config: 'Configuration',
  anticheat: 'Anti-cheat',
  hybrid: 'Hybride',
};

export function DeploymentsCard({ server: s, notify, notifyError }: TabProps) {
  const [list, setList] = useState<DeploymentRecord[] | null>(null);
  const [confirm, setConfirm] = useState<DeploymentRecord | null>(null);
  const [noteEdit, setNoteEdit] = useState<{ id: string; note: string } | null>(null);
  const { busy, run } = useRunner(notify, notifyError);
  const load = () => call<DeploymentRecord[]>('deploy:list', { id: s.id }).then(setList, notifyError);
  useEffect(() => {
    void load();
  }, [s.id, s.status]);
  const failed = list?.find((d) => d.startCheck === 'failed' && d.status === 'ok' && d.before);
  const stopped = stoppedOf(s);

  return (
    <div className="card">
      <h3>Déploiements (chaque changement du serveur)</h3>
      {failed && (
        <div className="alert warn">
          Le serveur ne démarre plus depuis « {failed.summary} ».
          <button className="primary" style={{ marginLeft: 10 }} disabled={busy || !stopped} onClick={() => setConfirm(failed)}>
            Revenir à l'état d'avant
          </button>
        </div>
      )}
      {list && list.length === 0 && <div className="muted small">Aucun déploiement enregistré pour l'instant.</div>}
      {list && list.length > 0 && (
        <table>
          <thead>
            <tr>
              <th>Date</th>
              <th>Type</th>
              <th>Ce qui a changé</th>
              <th>Taille</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {list.slice(0, 50).map((d) => (
              <tr key={d.id}>
                <td className="small">{fmtDate(d.at)}</td>
                <td>
                  {KIND_LABEL[d.kind]}
                  <div className="small">
                    {d.status === 'failed' && <span style={{ color: 'var(--danger)' }}>échoué</span>}
                    {d.status === 'rolled-back' && <span className="muted">annulé</span>}
                    {d.status === 'ok' && d.startCheck === 'ok' && <span style={{ color: 'var(--accent)' }}>démarrage ok</span>}
                    {d.status === 'ok' && d.startCheck === 'failed' && <span style={{ color: 'var(--danger)' }}>ne démarre plus</span>}
                    {d.status === 'ok' && d.startCheck === 'pending' && <span className="muted">pas encore démarré</span>}
                  </div>
                </td>
                <td style={{ maxWidth: 380 }}>
                  <b className="small">{d.summary}</b>
                  {d.changes.slice(0, 4).map((c, i) => (
                    <div key={i} className="muted small" style={{ wordBreak: 'break-word' }}>
                      {c}
                    </div>
                  ))}
                  {d.error && <div className="small" style={{ color: 'var(--danger)' }}>{d.error}</div>}
                  {d.note && <div className="small">Note : {d.note}</div>}
                </td>
                <td className="small">
                  {fmtBytes(d.sizeBytes)}
                  {d.scope === 'configs' && <div className="muted">configs</div>}
                </td>
                <td className="act">
                  <div className="row">
                    <button className="ghost" onClick={() => setNoteEdit({ id: d.id, note: d.note })}>
                      Note
                    </button>
                    {d.before && d.status !== 'rolled-back' && (
                      <button disabled={busy || !stopped} title={stopped ? '' : 'Arrête le serveur'} onClick={() => setConfirm(d)}>
                        Revenir avant
                      </button>
                    )}
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {confirm && (
        <Modal
          title="Revenir à l'état d'avant ?"
          confirm="Revenir en arrière"
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            const d = confirm;
            setConfirm(null);
            void run(() => call('deploy:rollback', { id: s.id, depId: d.id }), 'Retour en arrière effectué.').then(() => load());
          }}
        >
          <p>
            Le serveur revient à l'état d'avant « <b>{confirm.summary}</b> » ({fmtDate(confirm.at)}).
          </p>
          {confirm.scope === 'full' ? (
            <div className="alert warn small">Tout le serveur est restauré : le monde et tous les changements faits APRÈS cette date sont aussi annulés. L'état actuel est sauvegardé juste avant (« Avant restauration »).</div>
          ) : (
            <p className="muted small">Seuls les fichiers de configuration sont restaurés ; le monde n'est pas touché.</p>
          )}
        </Modal>
      )}
      {noteEdit && (
        <Modal
          title="Note personnelle"
          confirm="Enregistrer"
          onCancel={() => setNoteEdit(null)}
          onConfirm={() => {
            const n = noteEdit;
            setNoteEdit(null);
            void run(() => call('deploy:note', { id: s.id, depId: n.id, note: n.note })).then(() => load());
          }}
        >
          <input value={noteEdit.note} maxLength={500} onChange={(e) => setNoteEdit({ ...noteEdit, note: e.target.value })} />
        </Modal>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------
const DAYS = ['Dim', 'Lun', 'Mar', 'Mer', 'Jeu', 'Ven', 'Sam'];

export function ScheduleTab({ server: s, notify, notifyError }: TabProps) {
  const [tasks, setTasks] = useState<ScheduleTask[]>(s.schedule ?? []);
  const { busy, run } = useRunner(notify, notifyError);
  const dirty = JSON.stringify(tasks) !== JSON.stringify(s.schedule ?? []);
  const upd = (i: number, p: Partial<ScheduleTask>) => setTasks(tasks.map((t, j) => (j === i ? { ...t, ...p } : t)));

  return (
    <>
      <div className="alert info small">Les tâches s'exécutent uniquement quand l'application est ouverte. Avant un redémarrage programmé, les joueurs sont prévenus 60 secondes avant.</div>
      <div className="card">
        {tasks.length === 0 && <div className="muted small">Aucune tâche programmée.</div>}
        {tasks.map((t, i) => (
          <div key={t.id || i} className="row" style={{ padding: '8px 0', borderBottom: '1px solid var(--line)', flexWrap: 'wrap' }}>
            <label className="switch">
              <input type="checkbox" checked={t.enabled} onChange={(e) => upd(i, { enabled: e.target.checked })} />
            </label>
            <select value={t.kind} onChange={(e) => upd(i, { kind: e.target.value as ScheduleTask['kind'] })} style={{ width: 170 }}>
              <option value="restart">Redémarrage</option>
              <option value="backup">Backup</option>
            </select>
            <input type="time" value={t.time} onChange={(e) => upd(i, { time: e.target.value })} style={{ width: 120 }} />
            {DAYS.map((d, k) => (
              <label key={k} className="switch small" style={{ gap: 4 }}>
                <input type="checkbox" checked={t.days.includes(k)} onChange={(e) => upd(i, { days: e.target.checked ? [...t.days, k] : t.days.filter((x) => x !== k) })} />
                {d}
              </label>
            ))}
            <span className="grow muted small">{t.lastRun ? `Dernière fois : ${t.lastRun}, ${t.lastResult ?? ''}` : ''}</span>
            <button className="ghost" onClick={() => setTasks(tasks.filter((_, j) => j !== i))}>
              Supprimer
            </button>
          </div>
        ))}
        <div className="row" style={{ marginTop: 10 }}>
          <button onClick={() => setTasks([...tasks, { id: '', kind: 'backup', days: [0, 1, 2, 3, 4, 5, 6], time: '04:00', enabled: true }])}>+ Backup quotidien</button>
          <button onClick={() => setTasks([...tasks, { id: '', kind: 'restart', days: [0, 1, 2, 3, 4, 5, 6], time: '05:00', enabled: true }])}>+ Redémarrage quotidien</button>
          <span className="grow" />
          <button className="primary" disabled={busy || !dirty} onClick={() => void run(() => call('schedule:set', { id: s.id, tasks }), 'Planning enregistré.')}>
            Enregistrer
          </button>
        </div>
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------
// Changement de version (onglet Gestion)
// ---------------------------------------------------------------------------
export function VersionCard({ server: s, notify, notifyError }: TabProps) {
  const [versions, setVersions] = useState<VersionOption[] | null>(null);
  const [mc, setMc] = useState(s.mcVersion);
  const [confirm, setConfirm] = useState(false);
  const { busy, run } = useRunner(notify, notifyError);
  useEffect(() => {
    call<VersionOption[]>('versions:mc', { type: s.type }).then(setVersions, () => setVersions([]));
  }, [s.type]);
  // Seulement la version actuelle et les plus récentes (la liste arrive de la plus récente à la plus ancienne).
  const stable = (versions ?? []).filter((v) => v.stable);
  const idx = stable.findIndex((v) => v.id === s.mcVersion);
  const newer = idx >= 0 ? stable.slice(0, idx + 1) : stable.slice(0, 20);
  return (
    <div className="card">
      <h3>Version de Minecraft</h3>
      <div className="row">
        <select value={mc} onChange={(e) => setMc(e.target.value)} disabled={!versions}>
          {newer.map((v) => (
            <option key={v.id} value={v.id}>
              {v.id}
              {v.id === s.mcVersion ? ' (actuelle)' : ''}
            </option>
          ))}
        </select>
        <button disabled={busy || !stoppedOf(s)} onClick={() => setConfirm(true)}>
          {mc === s.mcVersion ? `Mettre à jour ${SERVER_TYPE_INFO[s.type].label}` : `Passer en ${mc}`}
        </button>
      </div>
      <div className="muted small" style={{ marginTop: 6 }}>
        Impossible de revenir à une version plus ancienne. {(s.type === 'fabric' || s.type === 'forge' || s.type === 'neoforge' || s.type === 'paper' || s.type === 'purpur') && 'Vérifie que tes mods/plugins existent pour la nouvelle version.'}
      </div>
      {confirm && (
        <Modal
          title={`Passer en ${SERVER_TYPE_INFO[s.type].label} ${mc} ?`}
          confirm="Changer de version"
          onCancel={() => setConfirm(false)}
          onConfirm={() => {
            setConfirm(false);
            void run(() => call('version:change', { id: s.id, type: s.type, mc, loader: null }), 'Version changée. Démarre le serveur pour vérifier.');
          }}
        >
          <p>Les fichiers du serveur sont téléchargés depuis la source officielle (empreinte vérifiée). Le monde sera converti au premier démarrage.</p>
        </Modal>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Activer les plugins sur un serveur moddé (hybride)
// ---------------------------------------------------------------------------
export function HybridTab(props: TabProps) {
  const { server: s, notify, notifyError } = props;
  const [opts, setOpts] = useState<HybridOption[] | null>(null);
  const [warn, setWarn] = useState<HybridOption | null>(null);
  const [confirmOff, setConfirmOff] = useState(false);
  const { busy, run } = useRunner(notify, notifyError);
  const stopped = stoppedOf(s);
  useEffect(() => {
    if (!s.hybrid) call<HybridOption[]>('hybrid:options', { id: s.id }).then(setOpts, notifyError);
  }, [s.id, s.hybrid]);

  if (s.hybrid) {
    return (
      <>
        <div className="card">
          <div className="row">
            <h3 className="grow" style={{ margin: 0 }}>
              Plugins activés avec {s.hybrid.kind === 'arclight' ? 'Arclight' : 'Youer'} {s.hybrid.version}
            </h3>
            <button disabled={busy || !stopped} onClick={() => setConfirmOff(true)}>
              Désactiver les plugins…
            </button>
          </div>
        </div>
        <ContentTab {...props} kind="plugin" />
        {confirmOff && (
          <Modal
            title="Désactiver les plugins ?"
            confirm="Désactiver"
            onCancel={() => setConfirmOff(false)}
            onConfirm={() => {
              setConfirmOff(false);
              void run(() => call('hybrid:disable', { id: s.id }), 'Plugins désactivés : le serveur redevient un serveur moddé classique.');
            }}
          >
            <p>Le serveur repart avec son loader d'origine. Le dossier plugins/ est conservé mais ignoré. Backup complet avant.</p>
          </Modal>
        )}
      </>
    );
  }

  const t = s.hybridTest;
  return (
    <div className="card">
      <h3>Activer les plugins (serveur hybride)</h3>
      <p className="small">
        Un serveur hybride fait tourner tes <b>mods</b> et des <b>plugins</b> Bukkit/Spigot/Paper en même temps (anti-cheat, protection, outils d'administration). C'est moins stable qu'un serveur Paper ou qu'un serveur moddé seul : certaines combinaisons mod + plugin plantent ou corrompent des données.
      </p>
      {!stopped && <div className="alert info small">Arrête le serveur : le test copie le monde, qui doit être dans un état cohérent.</div>}
      {!opts && <div className="muted">Vérification des versions officielles…</div>}
      {opts &&
        opts.map((o) => {
          const tested = t && t.key === o.key;
          return (
            <div key={o.key} className="card" style={{ background: 'var(--bg)', opacity: o.available ? 1 : 0.55 }}>
              <div className="row">
                <b className="grow">
                  {o.label}
                  {o.available && o.prerelease && <span className="badge warn" style={{ marginLeft: 8 }}>{o.kind === 'youer' ? 'build quotidien' : 'pré-version'}</span>}
                </b>
                {o.available && (
                  <>
                    <button disabled={busy || !stopped} onClick={() => setWarn(o)}>
                      Tester sur une copie
                    </button>
                    <button className="primary" disabled={busy || !stopped || !tested || !t!.ok} title={tested && t!.ok ? '' : 'Teste d\'abord sur une copie'} onClick={() => void run(() => call('hybrid:apply', { id: s.id, key: o.key }), 'Plugins activés. Démarre le serveur.')}>
                      Activer
                    </button>
                  </>
                )}
              </div>
              {!o.available && <div className="small" style={{ marginTop: 4 }}>Impossible : {o.reason}</div>}
              {tested && (
                <div className={`alert ${t!.ok ? 'info' : 'error'} small`} style={{ marginTop: 8 }}>
                  {t!.ok ? `Test réussi le ${fmtDate(t!.at)} (${t!.seconds} s) : le serveur démarre avec tes mods sur une copie du monde.` : `Test échoué le ${fmtDate(t!.at)} : le serveur n'a pas démarré. N'active pas cet hybride.`}
                  {!t!.ok && <div className="console" style={{ height: 160, marginTop: 6 }}><div className="out">{t!.tail.slice(-15).map((l, i) => <div key={i}>{l}</div>)}</div></div>}
                </div>
              )}
            </div>
          );
        })}
      {warn && (
        <Modal
          title={`Tester ${warn.label} ?`}
          confirm="Lancer le test"
          onCancel={() => setWarn(null)}
          onConfirm={() => {
            const o = warn;
            setWarn(null);
            void run(() => call('hybrid:test', { id: s.id, key: o.key }), 'Test terminé : regarde le résultat.');
          }}
        >
          <p>L'application copie ton serveur (monde compris) dans un dossier de travail, y installe {warn.label} et le démarre, accessible depuis ce PC uniquement. Ton vrai serveur n'est pas touché ; la copie est supprimée après.</p>
          <div className="alert warn small">{warn.label} est du code exécuté sur ton PC, et il télécharge au premier démarrage des bibliothèques (loader et Minecraft) : tout ne peut pas être vérifié par l'application. Le premier démarrage peut prendre plusieurs minutes.</div>
        </Modal>
      )}
    </div>
  );
}
