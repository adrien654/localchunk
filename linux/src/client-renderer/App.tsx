import { useEffect, useState } from 'react';
import { locale, t, tj } from '../shared/i18n';
import { LanguagePicker } from './LanguagePicker';

// Types échangés avec le processus principal du client.
type GuestState = 'idle' | 'searching' | 'connecting' | 'connected' | 'error';
interface GuestView {
  state: GuestState;
  serverKey: string | null;
  serverShort: string | null;
  serverName: string | null;
  localPort: number | null;
  error: string | null;
  connections: number;
  pinned: boolean;
  mc: { ok: boolean; version: string | null; online: number | null; max: number | null; error: string | null; hostLost?: boolean } | null;
}
interface Saved {
  id: string;
  name: string;
  serverKey: string;
  lastJoin: string | null;
}
interface Invite {
  serverKey: string | null;
  code: string;
  name: string | null;
}
interface State {
  view: GuestView | null;
  servers: Saved[];
  playerName: string;
  invite: Invite | null;
  version: string;
  license: string;
  disclaimer: string;
  hasProject: boolean;
}
interface UpdateView {
  manualUrl: string | null;
  status: string;
  available: string | null;
  auto: boolean;
  progress: number | null;
}
type Res<T> = { ok: true; data: T } | { ok: false; error: { message: string; hint: string } };

interface ClientApi {
  invoke(c: string, p?: unknown): Promise<unknown>;
  on(c: string, cb: (d: unknown) => void): () => void;
}
const api = (window as unknown as { api: ClientApi }).api;

class ApiError extends Error {
  constructor(readonly e: { message: string; hint: string }) {
    super(e.message);
  }
}
async function call<T>(c: string, p?: unknown): Promise<T> {
  const r = (await api.invoke(c, p)) as Res<T>;
  if (!r.ok) throw new ApiError(r.error);
  return r.data;
}

const STEP: Record<GuestState, string> = {
  idle: '',
  searching: t('Recherche du serveur sur le réseau P2P…'),
  connecting: t('Connexion directe et chiffrée à l\'hôte…'),
  connected: t('Connecté'),
  error: t('Échec'),
};

export function App() {
  const [st, setSt] = useState<State | null>(null);
  const [view, setView] = useState<GuestView | null>(null);
  const [input, setInput] = useState('');
  const [save, setSave] = useState(true);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<{ message: string; hint: string } | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [linkFrom, setLinkFrom] = useState<string | null>(null);
  const [upd, setUpd] = useState<UpdateView | null>(null);
  const [presence, setPresence] = useState<boolean | null>(null);

  const applyInvite = (inv: Invite | null) => {
    if (!inv) return;
    setInput(inv.serverKey ? `localchunk://join?s=${inv.serverKey}&c=${inv.code}` : inv.code);
    setLinkFrom(inv.name ?? t('un serveur LocalChunk'));
  };

  useEffect(() => {
    void call<State>('client:state').then((s) => {
      setSt(s);
      setView(s.view);
      setName(s.playerName);
      applyInvite(s.invite);
    });
    const off1 = api.on('client:changed', (v) => setView(v as GuestView));
    const off2 = api.on('client:invite', (i) => applyInvite(i as Invite));
    void call<{ on: boolean }>('presence:get').then((r) => setPresence(r.on), () => undefined);
    void call<UpdateView>('update:state').then(setUpd, () => undefined);
    const off3 = api.on('update:changed', (u) => setUpd(u as UpdateView));
    return () => {
      off1();
      off2();
      off3();
    };
  }, []);

  const flash = (m: string) => {
    setToast(m);
    setTimeout(() => setToast(null), 2500);
  };
  const run = async <T,>(fn: () => Promise<T>): Promise<T | null> => {
    setBusy(true);
    setErr(null);
    try {
      return await fn();
    } catch (e) {
      setErr(e instanceof ApiError ? e.e : { message: t('Erreur inattendue.'), hint: t('Réessaie.') });
      return null;
    } finally {
      setBusy(false);
    }
  };
  const refresh = () => call<State>('client:state').then((s) => setSt(s));

  if (!st) return <div className="boot"><span className="brand-block" />{t('LocalChunk…')}</div>;
  const connected = view?.state === 'connected';
  const working = view?.state === 'searching' || view?.state === 'connecting';
  const address = view?.localPort ? (view.localPort === 25565 ? '127.0.0.1' : `127.0.0.1:${view.localPort}`) : '';

  const join = () =>
    void run(async () => {
      await call('client:setName', { name });
      await call('client:join', { input, save });
      setLinkFrom(null);
      await refresh();
    });

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-block" aria-hidden="true" />{t('LocalChunk Client')}</div>
        <div className="list">
          <div className="sep">{t('Mes serveurs')}</div>
          {st.servers.length === 0 && <div className="muted small" style={{ padding: 10 }}>{t('Les serveurs rejoints apparaîtront ici.')}</div>}
          {st.servers.map((s) => {
            const active = connected && view?.serverKey === s.serverKey;
            return (
              <div key={s.id} className={`item ${active ? 'active' : ''}`} role="button" tabIndex={0} title={t('Rejoindre')} onClick={() => !busy && !active && void run(() => call('client:joinSaved', { id: s.id }).then(refresh))} onKeyDown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLElement).click()}>
                <span className={`dot ${active ? 'on' : ''}`} />
                <div className="grow" style={{ minWidth: 0 }}>
                  <div className="ellipsis" style={{ fontSize: 14 }}>{s.name}</div>
                  <div className="sub">{s.lastJoin ? t('rejoint le {0}', new Date(s.lastJoin).toLocaleDateString(locale())) : ''}</div>
                </div>
                <button className="ghost small" title={t('Oublier ce serveur')} onClick={(e) => {
                  e.stopPropagation();
                  void call<Saved[]>('client:forget', { id: s.id }).then(() => refresh());
                }}>
                  ✕
                </button>
              </div>
            );
          })}
        </div>
        <div className="foot muted small">
          <LanguagePicker compact invoke={(c, p) => call(c, p)} />
          v{st.version} · {st.license}
          {upd?.status === 'up-to-date' && t(' · à jour')}
          {upd?.status === 'downloading' && t(' · mise à jour {0} %', Math.round((upd.progress ?? 0) * 100))}
          <div>
            {st.hasProject && (
              <button className="link" style={{ paddingLeft: 0 }} onClick={() => void call('app:openProject')}>{t('Code source')}</button>
            )}
            <button className="link" style={{ paddingLeft: st.hasProject ? 4 : 0 }} onClick={() => void call('app:openNotices')}>{t('Composants tiers')}</button>
          </div>
          {upd && upd.status !== 'disabled' && (
            <button
              className={upd.status === 'ready' ? 'primary' : ''}
              style={{ width: '100%', marginTop: 8 }}
              disabled={upd.status === 'checking' || upd.status === 'downloading'}
              onClick={() => void (upd.status === 'ready' ? call('update:install') : call<UpdateView>('update:check').then(setUpd, () => undefined))}
            >
              {upd.status === 'ready'
                ? t('Mettre à jour (v{0})', upd.available ?? '')
                : upd.status === 'checking'
                  ? t('Recherche de mise à jour…')
                  : upd.status === 'downloading'
                    ? t('Téléchargement… {0} %', Math.round((upd.progress ?? 0) * 100))
                    : t('Rechercher une mise à jour')}
            </button>
          )}
          {upd?.status === 'error' && <div style={{ fontSize: 12, color: 'var(--bad, #d36b5f)', marginTop: 4 }}>{t('Vérification impossible pour le moment.')}</div>}
          {upd && upd.status !== 'disabled' && (
            <label className="check" style={{ fontSize: 12, color: 'var(--ash)', margin: '6px 0 0' }}>
              <input type="checkbox" checked={upd.auto} onChange={(e) => void call('update:setAuto', { on: e.target.checked }).then(() => setUpd({ ...upd, auto: e.target.checked }))} />
              <span>{t('Mises à jour automatiques')}</span>
            </label>
          )}
          {presence !== null && (
            <label className="check" style={{ fontSize: 12, color: 'var(--ash)', margin: '6px 0 0' }}>
              <input type="checkbox" checked={presence} onChange={(e) => void call<{ on: boolean }>('presence:set', { on: e.target.checked }).then((r) => setPresence(r.on), () => undefined)} />
              <span>{t('Afficher LocalChunk sur mon profil Discord')}</span>
            </label>
          )}
        </div>
      </aside>

      <main className="main">
        <div className="header">
          <div className="grow">
            <h2>{connected ? (view?.serverName ?? t('Serveur LocalChunk')) : t('Rejoindre un serveur')}</h2>
            <div className="meta">{connected ? t('Identité du serveur : {0}', view?.serverShort) : t('Avec le lien ou le code donné par l\'hôte.')}</div>
          </div>
          {connected && <span className="badge on">{t('Connecté')}</span>}
        </div>
        <div className="content">
          {upd?.manualUrl && upd.available && (
            <div className="alert info row">
              <span className="grow">{tj('La version {0} de LocalChunk Client est disponible.', upd.available)}</span>
              <button className="primary" onClick={() => void call('app:openReleases')}>{t('Télécharger')}</button>
            </div>
          )}
          {upd?.status === 'ready' && (
            <div className="alert info row">
              <span className="grow">{tj('La version {0} de LocalChunk Client est prête (vérifiée). Elle s\'installera à la fermeture.', upd.available)}</span>
              <button className="primary" onClick={() => void call('update:install')}>{t('Redémarrer maintenant')}</button>
            </div>
          )}
          {err && (
            <div className="alert error">
              {err.message}
              {err.hint && <div className="hint">{err.hint}</div>}
            </div>
          )}

          {connected ? (
            <>
              {view && !view.pinned && <div className="alert warn small">{t('Tu as rejoint avec le code seul. Pour être sûr que c\'est le bon serveur, demande à l\'hôte son lien d\'invitation : il contient l\'identité du serveur.')}</div>}
              <div className="card">
                <h3>{t('Adresse à mettre dans Minecraft')}</h3>
                <div className="row">
                  <span className="code-big grow">{address}</span>
                  <button className="primary" onClick={() => void call('client:copy', { text: address }).then(() => flash(t('Adresse copiée.')))}>{t('Copier')}</button>
                </div>
                <ol className="small" style={{ margin: '14px 0 0', paddingLeft: 18, lineHeight: 1.8 }}>
                  <li>{t('Lance Minecraft Java (même version que le serveur).')}</li>
                  <li>{t('Multijoueur › Ajouter un serveur › Adresse :')}{' '}<b>{address}</b></li>
                  <li>{t('Rejoindre. Garde LocalChunk Client ouvert pendant que tu joues.')}</li>
                </ol>
              </div>
              <div className="grid2">
                <div className="card">
                  <h3>{t('Connexion')}</h3>
                  <div className="row small">
                    {view?.mc === null ? (
                      <span className="badge warn">{t('Test du serveur Minecraft…')}</span>
                    ) : view?.mc?.ok ? (
                      <span className="badge on">{t('Serveur Minecraft joignable')}</span>
                    ) : (
                      <span className="badge warn">{t('Serveur Minecraft injoignable')}</span>
                    )}
                    <span className="grow" />
                    <button disabled={busy} onClick={() => void run(() => call('client:probe'))}>{t('Tester')}</button>
                  </div>
                  {view?.mc?.ok && (
                    <div className="small" style={{ marginTop: 6 }}>{t('Version du serveur :')}{' '}<b>{view.mc.version ?? '?'}</b>{' '}{tj('· joueurs {0}/{1}', view.mc.online ?? '?', view.mc.max ?? '?')}<div className="muted">{t('Lance Minecraft dans cette version (avec le même loader et les mêmes mods si le serveur est moddé).')}</div>
                    </div>
                  )}
                  {view?.mc && !view.mc.ok && <div className="alert warn small" style={{ marginTop: 6 }}>{view.mc.error}<div className="hint">{view.mc.hostLost ? t('Vérifie que son serveur est allumé en mode « LocalChunk P2P ».') : t('La connexion P2P fonctionne ; c\'est le serveur Minecraft de l\'hôte qui ne répond pas. Demande-lui de vérifier qu\'il est allumé.')}</div></div>}
                  <div className="small" style={{ marginTop: 6 }}>{t('Connexions Minecraft actives :')}{' '}<b>{view?.connections ?? 0}</b>
                  </div>
                  <div className="muted small" style={{ marginTop: 6 }}>{t('Le trafic va directement de ton PC à celui de l\'hôte, chiffré de bout en bout. Le port local n\'est accessible que depuis ce PC.')}</div>
                </div>
                <div className="card">
                  <h3>{t('Terminer')}</h3>
                  <p className="small muted">{t('Ferme la connexion avec l\'hôte (Minecraft sera déconnecté).')}</p>
                  <button className="danger" disabled={busy} onClick={() => void run(() => call('client:leave'))}>{t('Se déconnecter')}</button>
                </div>
              </div>
            </>
          ) : (
            <div className="card" style={{ maxWidth: 620 }}>
              {linkFrom && <div className="alert info small">{tj('Invitation reçue de « {0} ». Vérifie que tu fais confiance à l\'hôte, puis clique sur Rejoindre.', linkFrom)}</div>}
              <label style={{ marginTop: 0 }}>{t('Lien ou code du serveur')}</label>
              <input value={input} placeholder="localchunk://join?…  /  AB12-CD34" maxLength={400} spellCheck={false} autoFocus onChange={(e) => setInput(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && input && !busy && join()} />
              <label>{t('Ton nom (facultatif, visible par l\'hôte)')}</label>
              <input value={name} placeholder={t('Pseudo')} maxLength={40} onChange={(e) => setName(e.target.value)} />
              <label className="check">
                <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} />
                <span>{t('Enregistrer ce serveur (le code reste sur ce PC, protégé par ton système)')}</span>
              </label>
              <div className="row" style={{ marginTop: 10 }}>
                <button className="primary" disabled={busy || !input.trim()} onClick={join}>{t('Rejoindre')}</button>
                {working && <span className="muted small">{STEP[view!.state]}</span>}
              </div>
              {(busy || working) && <div className="progress indet"><div /></div>}
              <div className="muted small" style={{ marginTop: 14 }}>{t('Aucun compte, aucune box à configurer : LocalChunk trouve l\'hôte sur un réseau P2P public et ouvre une connexion directe entre vos deux PC. Si le serveur a une whitelist, l\'hôte doit aussi y ajouter ton pseudo Minecraft.')}</div>
              <div className="muted small" style={{ marginTop: 10 }}>{st.disclaimer}</div>
            </div>
          )}
        </div>
      </main>
      {toast && (
        <div className="toasts">
          <div className="alert info">{toast}</div>
        </div>
      )}
    </div>
  );
}
