import { useEffect, useState } from 'react';
import type { FileEntry, PlayerAction, PlayerLists, PropsForm, ServerView } from '../shared/types';
import { call, errorText, fmtBytes, fmtDate } from './api';
import type { Notify, NotifyError } from './App';
import { Dialog } from './Dialog';
import { t, tj } from '../shared/i18n';

interface TabProps {
  server: ServerView;
  notify: Notify;
  notifyError: NotifyError;
}

const NAME_RE = /^[A-Za-z0-9_]{3,16}$/;

// ---------------------------------------------------------------------------
// Joueurs
// ---------------------------------------------------------------------------
export function PlayersTab({ server: s, notify, notifyError }: TabProps) {
  const [lists, setLists] = useState<PlayerLists | null>(null);
  const [name, setName] = useState('');
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [confirmOp, setConfirmOp] = useState<string | null>(null);
  const running = s.status === 'running';

  const load = () => call<PlayerLists>('players:list', { id: s.id }).then(setLists, notifyError);
  useEffect(() => {
    void load();
  }, [s.id, s.status, s.players.length]);

  async function act(action: PlayerAction, player: string, ok: string) {
    setBusy(true);
    try {
      await call('players:action', { id: s.id, action, name: player, reason });
      notify({ kind: 'info', message: ok });
      setReason('');
      await load();
    } catch (e) {
      notifyError(e);
    } finally {
      setBusy(false);
    }
  }

  const valid = NAME_RE.test(name);
  return (
    <>
      {!running && <div className="alert info">{t('Serveur éteint : les joueurs ajoutés à la whitelist le seront automatiquement au prochain démarrage (le serveur retrouve alors leur compte Minecraft). Pour opérer, expulser ou bannir, démarre le serveur.')}</div>}
      <div className="card">
        <h3>{t('Action sur un joueur')}</h3>
        <div className="row">
          <input className="grow" value={name} maxLength={16} onChange={(e) => setName(e.target.value.trim())} placeholder={t('Pseudo Minecraft (ex : Steve)')} />
          <input className="grow" value={reason} maxLength={100} onChange={(e) => setReason(e.target.value)} placeholder={t('Raison (kick / ban, facultatif)')} />
        </div>
        {name && !valid && <div className="small" style={{ color: 'var(--danger)', marginTop: 4 }}>{t('Un pseudo fait 3 à 16 caractères : lettres, chiffres et « _ ».')}</div>}
        <div className="row" style={{ marginTop: 10, flexWrap: 'wrap' }}>
          <button className="primary" disabled={!valid || busy} onClick={() => void act('whitelist-add', name, running ? t('{0} ajouté à la whitelist.', name) : t('{0} sera ajouté à la whitelist au prochain démarrage.', name))}>{t('Ajouter à la whitelist')}</button>
          <button disabled={!valid || busy || !running} onClick={() => void act('kick', name, t('{0} expulsé.', name))}>{t('Expulser (kick)')}</button>
          <button className="danger" disabled={!valid || busy || !running} onClick={() => void act('ban', name, t('{0} banni.', name))}>{t('Bannir')}</button>
          <button disabled={!valid || busy || !running} onClick={() => setConfirmOp(name)}>{t('Rendre opérateur…')}</button>
        </div>
      </div>

      <div className="grid2">
        <PlayerList title={t('Connectés ({0})', lists?.online.length ?? 0)} names={lists?.online ?? []} empty={running ? t('Personne pour l\'instant.') : t('Serveur éteint.')} actions={(n) => [{ label: t('Kick'), disabled: busy, run: () => void act('kick', n, t('{0} expulsé.', n)) }]} />
        <PlayerList title={`Whitelist (${lists?.whitelist.length ?? 0})${(s.pendingWhitelist ?? []).length ? t(' + {0} en attente', s.pendingWhitelist!.length) : ''}`} names={lists?.whitelist ?? []} pending={s.pendingWhitelist} empty={s.whitelist ? t('Vide : personne ne peut entrer.') : t('Vide (whitelist désactivée).')} actions={(n) => [{ label: t('Retirer'), disabled: busy, run: () => void act('whitelist-remove', n, t('{0} retiré de la whitelist.', n)) }]} />
        <PlayerList title={t('Opérateurs ({0})', lists?.ops.length ?? 0)} names={lists?.ops ?? []} empty={t('Personne (recommandé).')} actions={(n) => [{ label: t('Retirer'), disabled: busy, run: () => void act('deop', n, t('{0} n\'est plus opérateur.', n)) }]} />
        <div className="card">
          <h3>{tj('Bannis ({0})', lists?.banned.length ?? 0)}</h3>
          {lists && lists.banned.length === 0 && <div className="muted small">{t('Personne.')}</div>}
          {lists?.banned.map((b) => (
            <div key={b.name} className="row" style={{ padding: '4px 0' }}>
              <div className="grow">
                {b.name}
                {b.reason && <div className="muted small">{b.reason}</div>}
              </div>
              <button disabled={busy} onClick={() => void act('pardon', b.name, t('{0} débanni.', b.name))}>{t('Débannir')}</button>
            </div>
          ))}
        </div>
      </div>
      {s.network === 'playit' && <div className="muted small">{t('Mode playit : les bannissements se font par compte (pseudo), pas par adresse IP, car tous les joueurs passent par la même adresse.')}</div>}

      {confirmOp && (
        <Dialog label={t('Rendre {0} opérateur ?', confirmOp)} onClose={() => setConfirmOp(null)}>
            <h2 style={{ marginBottom: 12 }}>{tj('Rendre {0} opérateur ?', confirmOp)}</h2>
            <p>{t('Un opérateur peut tout faire sur le serveur : se donner des objets, changer le mode de jeu, bannir des joueurs, arrêter le serveur. Ne le donne qu\'à une personne de totale confiance.')}</p>
            <div className="actions">
              <button className="ghost" onClick={() => setConfirmOp(null)}>{t('Annuler')}</button>
              <button
                className="danger"
                onClick={() => {
                  const n = confirmOp;
                  setConfirmOp(null);
                  void act('op', n, t('{0} est maintenant opérateur.', n));
                }}
              >{t('Rendre opérateur')}</button>
            </div>
        </Dialog>
      )}
    </>
  );
}

/** pending : joueurs ajoutés serveur éteint, appliqués au prochain démarrage. */
function PlayerList(props: { title: string; names: string[]; pending?: string[]; empty: string; actions: (n: string) => { label: string; disabled: boolean; run: () => void }[] }) {
  const rows = [...props.names.map((n) => ({ n, label: n })), ...(props.pending ?? []).map((n) => ({ n, label: t('{0} (au prochain démarrage)', n) }))];
  return (
    <div className="card">
      <h3>{props.title}</h3>
      {rows.length === 0 && <div className="muted small">{props.empty}</div>}
      {rows.map(({ n, label }) => (
        <div key={label} className="row" style={{ padding: '4px 0' }}>
          <span className="grow">{label}</span>
          {props.actions(n).map((a) => (
            <button key={a.label} disabled={a.disabled} onClick={a.run}>
              {a.label}
            </button>
          ))}
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Fichiers
// ---------------------------------------------------------------------------
export function FilesTab({ server: s, notify, notifyError, unsaved }: TabProps & { unsaved: { current: boolean } }) {
  const [rel, setRel] = useState('');
  const [entries, setEntries] = useState<FileEntry[] | null>(null);
  const [error, setError] = useState<{ message: string; hint: string } | null>(null);
  const [open, setOpen] = useState<{ rel: string; content: string; original: string; editable: boolean } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setEntries(null);
    setError(null);
    call<FileEntry[]>('files:list', { id: s.id, rel }).then(setEntries, (e) => setError(errorText(e)));
  }, [s.id, rel]);

  const join = (name: string) => (rel ? `${rel}/${name}` : name);
  const parts = rel ? rel.split('/') : [];

  async function openFile(e: FileEntry) {
    try {
      const content = await call<string>('files:read', { id: s.id, rel: join(e.name) });
      setOpen({ rel: join(e.name), content, original: content, editable: e.editable });
    } catch (err) {
      notifyError(err);
    }
  }
  async function save() {
    if (!open) return;
    setBusy(true);
    try {
      await call('files:write', { id: s.id, rel: open.rel, content: open.content });
      setOpen({ ...open, original: open.content });
      notify({ kind: 'info', message: t('Fichier enregistré.'), hint: s.status === 'running' ? t('La plupart des réglages ne s\'appliquent qu\'au prochain redémarrage.') : undefined });
    } catch (err) {
      notifyError(err);
    } finally {
      setBusy(false);
    }
  }

  const dirty = !!open && open.content !== open.original;
  unsaved.current = dirty;
  if (open) {
    return (
      <div className="console">
        <div className="row" style={{ marginBottom: 8 }}>
          <button
            onClick={() => {
              if (!dirty || window.confirm(t('Fermer sans enregistrer les modifications ?'))) setOpen(null);
            }}
          >{t('Retour')}</button>
          <code className="grow">{open.rel}</code>
          {!open.editable && <span className="badge">{t('lecture seule')}</span>}
          {open.editable && (
            <button className="primary" disabled={!dirty || busy} onClick={() => void save()}>{t('Enregistrer')}</button>
          )}
        </div>
        <textarea className="editor" value={open.content} readOnly={!open.editable} spellCheck={false} onChange={(e) => setOpen({ ...open, content: e.target.value })} />
      </div>
    );
  }

  return (
    <div className="card">
      <div className="row" style={{ marginBottom: 10, flexWrap: 'wrap' }}>
        <button className="ghost" onClick={() => setRel('')}>
          {s.name}
        </button>
        {parts.map((p, i) => (
          <span key={i} className="row">
            <span className="muted">/</span>
            <button className="ghost" onClick={() => setRel(parts.slice(0, i + 1).join('/'))}>
              {p}
            </button>
          </span>
        ))}
        <span className="grow" />
        <button onClick={() => void call('server:openFolder', { id: s.id }).catch(notifyError)}>{t('Ouvrir dans l\'explorateur Windows')}</button>
      </div>
      {error && (
        <div className="alert error">
          {error.message}
          <div className="hint">{error.hint}</div>
        </div>
      )}
      {!entries && !error && <div className="muted">{t('Chargement…')}</div>}
      {entries && (
        <table>
          <thead>
            <tr>
              <th>{t('Nom')}</th>
              <th>{t('Taille')}</th>
              <th>{t('Modifié')}</th>
            </tr>
          </thead>
          <tbody>
            {rel && (
              <tr className="clickable" onClick={() => setRel(parts.slice(0, -1).join('/'))}>
                <td><span className="ico dir" />..</td>
                <td />
                <td />
              </tr>
            )}
            {entries.map((e) => (
              <tr key={e.name} className={e.dir || e.viewable ? 'clickable' : ''} onClick={() => (e.dir ? setRel(join(e.name)) : e.viewable ? void openFile(e) : undefined)}>
                <td>
                  <span className={`ico ${e.dir ? 'dir' : e.editable ? 'edit' : ''}`} />
                  {e.name}
                </td>
                <td className="muted">{e.dir ? '' : fmtBytes(e.size)}</td>
                <td className="muted">{fmtDate(new Date(e.mtime).toISOString())}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Réglages du serveur
// ---------------------------------------------------------------------------
const LOCK_LABEL: Record<string, string> = {
  'online-mode': t('Mode en ligne (comptes officiels)'),
  'enable-rcon': t('RCON (contrôle à distance)'),
  'enable-query': t('Query'),
  'enable-command-block': t('Blocs de commande'),
  'server-ip': t('Adresse d\'écoute'),
  'server-port': t('Port'),
  'white-list': t('Whitelist'),
  'enforce-whitelist': t('Whitelist appliquée'),
  'management-server-enabled': t('Gestion à distance (1.21.9+)'),
};

export function SettingsTab({ server: s, notify, notifyError, unsaved }: TabProps & { unsaved: { current: boolean } }) {
  const [form, setForm] = useState<PropsForm | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const [port, setPort] = useState(String(s.port));
  const [busy, setBusy] = useState(false);

  const load = () =>
    call<PropsForm>('props:get', { id: s.id }).then((f) => {
      setForm(f);
      setValues(f.values);
    }, notifyError);
  useEffect(() => {
    // Premier démarrage : Minecraft vient de créer ses réglages, ils apparaissent sans changer d'onglet.
    if (!form || form.fields.length < 5) void load();
  }, [s.id, s.status]);

  async function run(fn: () => Promise<unknown>, ok: string) {
    setBusy(true);
    try {
      await fn();
      notify({ kind: 'info', message: ok });
      await load();
    } catch (e) {
      notifyError(e);
    } finally {
      setBusy(false);
    }
  }

  if (!form) return <div className="muted">{t('Chargement…')}</div>;
  const changed = Object.fromEntries(Object.entries(values).filter(([k, v]) => form.values[k] !== v));
  unsaved.current = Object.keys(changed).length > 0;
  const stopped = s.status === 'stopped' || s.status === 'crashed';

  return (
    <>
      <div className="card">
        <div className="row">
          <h3 className="grow" style={{ margin: 0 }}>{t('Jeu (server.properties)')}</h3>
          <button className="primary" disabled={busy || Object.keys(changed).length === 0} onClick={() => void run(() => call('props:set', { id: s.id, values: changed }), s.status === 'running' ? t('Réglages enregistrés : redémarre le serveur pour les appliquer.') : t('Réglages enregistrés.'))}>{t('Enregistrer')}</button>
        </div>
        {form.fields.length < 5 && <div className="alert info small">{t('Démarre le serveur une première fois : Minecraft génère alors tous ses réglages, qui apparaîtront ici.')}</div>}
        <div className="grid2">
          {form.fields.map((f) => (
            <div key={f.key}>
              {f.kind === 'bool' ? (
                <label className="switch" style={{ marginTop: 14 }}>
                  <input type="checkbox" checked={values[f.key] === 'true'} onChange={(e) => setValues({ ...values, [f.key]: String(e.target.checked) })} />
                  {f.label}
                </label>
              ) : (
                <>
                  <label>{f.label}</label>
                  {f.kind === 'enum' ? (
                    <select value={values[f.key]} onChange={(e) => setValues({ ...values, [f.key]: e.target.value })}>
                      {f.options!.map((o, i) => (
                        <option key={o} value={o}>
                          {f.labels?.[i] ?? o}
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input
                      value={values[f.key] ?? ''}
                      type={f.kind === 'int' ? 'number' : 'text'}
                      min={f.min}
                      max={f.max}
                      maxLength={f.key === 'motd' ? 59 : 100}
                      onChange={(e) => setValues({ ...values, [f.key]: e.target.value })}
                    />
                  )}
                </>
              )}
              {f.help && <div className="muted small">{f.help}</div>}
            </div>
          ))}
        </div>
      </div>

      <div className="grid2">
        <div className="card">
          <h3>{t('Port')}</h3>
          <div className="row">
            <input type="number" min={1024} max={65535} value={port} onChange={(e) => setPort(e.target.value)} />
            <button disabled={busy || !stopped || Number(port) === s.port} onClick={() => void run(() => call('servers:setPort', { id: s.id, port: Number(port) }), t('Port modifié.'))}>{t('Changer')}</button>
          </div>
          <div className="muted small" style={{ marginTop: 6 }}>{t('Serveur arrêté uniquement. Si tu utilises playit, mets aussi à jour le port local de ton tunnel sur playit.gg. Avec le mode Local, Windows redemandera l\'autorisation du pare-feu.')}</div>
        </div>
        <div className="card">
          <h3>{t('Icône')}</h3>
          <div className="muted small" style={{ marginBottom: 8 }}>{form.hasIcon ? t('Une icône est définie.') : t('Aucune icône.')}</div>
          <button
            disabled={busy}
            onClick={() =>
              void call<boolean>('servers:chooseIcon', { id: s.id }).then((ok) => {
                if (ok) {
                  notify({ kind: 'info', message: t('Icône modifiée (visible après redémarrage).') });
                  void load();
                }
              }, notifyError)
            }
          >{t('Choisir une image…')}</button>
        </div>
      </div>

      <div className="card">
        <h3>{t('Réglages de sécurité (imposés par l\'application)')}</h3>
        <table>
          <tbody>
            {Object.entries(form.locked).map(([k, v]) => (
              <tr key={k}>
                <td>{LOCK_LABEL[k] ?? k}</td>
                <td>
                  <code>{v || t('(toutes les cartes réseau)')}</code>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
