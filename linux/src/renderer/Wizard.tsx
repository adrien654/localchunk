import { useEffect, useState } from 'react';

/** Même contrôle que le processus principal (core/discord.ts). */
const WEBHOOK_RE = /^https:\/\/(?:(?:ptb|canary)\.)?(?:discord\.com|discordapp\.com)\/api\/webhooks\/\d{17,20}\/[A-Za-z0-9_-]{60,100}$/;
import type { AppInfo, ProgressEvent, ServerType, ServerView, VersionOption } from '../shared/types';
import { SERVER_TYPES, SERVER_TYPE_INFO } from '../shared/types';
import { call, errorText } from './api';
import type { NotifyError } from './App';
import { Dialog } from './Dialog';
import { ProgressBar } from './ServerPanel';
import { t, tj } from '../shared/i18n';

interface Preview {
  javaMajor: number;
  loaderVersion: string | null;
  warnings: string[];
  mode: 'jar' | 'installer';
}

const LOADER_LABEL: Record<ServerType, string | null> = {
  vanilla: null,
  paper: t('Build Paper'),
  purpur: t('Build Purpur'),
  fabric: t('Version de Fabric Loader'),
  forge: t('Version de Forge'),
  neoforge: t('Version de NeoForge'),
};

export function Wizard(props: { info: AppInfo; servers: ServerView[]; onClose: () => void; onCreated: (s: ServerView) => void; notifyError: NotifyError; progress: Record<string, ProgressEvent | undefined> }) {
  const { info } = props;
  const maxRam = Math.max(1024, info.totalRamMb - info.reservedRamMb);
  const [step, setStep] = useState(0);
  const [type, setType] = useState<ServerType>('paper');
  const [versions, setVersions] = useState<VersionOption[] | null>(null);
  const [mc, setMc] = useState('');
  const [loaders, setLoaders] = useState<VersionOption[] | null>(null);
  const [loader, setLoader] = useState<string>(''); // '' = automatique
  const [name, setName] = useState(t('Mon serveur'));
  const [ramGb, setRamGb] = useState(Math.min(4, Math.floor(maxRam / 1024)));
  const [preview, setPreview] = useState<Preview | null>(null);
  const [eula, setEula] = useState(false);
  const [webhook, setWebhook] = useState('');
  const webhookOk = !webhook.trim() || WEBHOOK_RE.test(webhook.trim());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ message: string; hint: string } | null>(null);

  useEffect(() => {
    setVersions(null);
    setMc('');
    setError(null);
    let live = true;
    call<VersionOption[]>('versions:mc', { type }).then(
      (v) => {
        if (!live) return;
        setVersions(v);
        setMc(v.find((x) => x.stable)?.id ?? v[0]?.id ?? '');
      },
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [type]);

  useEffect(() => {
    setLoaders(null);
    setLoader('');
    // au changement de type, « mc » vaut encore la version de l'ANCIEN type (ex. 26.4.1 qui n'existe pas
    // chez Purpur) : on attend que la version appartienne à la liste du type choisi. Réponses périmées ignorées.
    if (!mc || type === 'vanilla' || !versions?.some((v) => v.id === mc)) return;
    let live = true;
    call<VersionOption[]>('versions:loaders', { type, mc }).then(
      (l) => live && setLoaders(l),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [type, mc, versions]);

  useEffect(() => {
    if (step !== 3) return;
    setPreview(null);
    setError(null);
    call<Preview>('install:preview', { type, mc, loader: loader || null }).then(setPreview, (e) => setError(errorText(e)));
  }, [step, type, mc, loader]);

  const creating = props.servers.find((s) => s.status === 'installing' && s.name === name.trim());
  const prog = creating ? props.progress[creating.id] : undefined;

  async function create() {
    setBusy(true);
    setError(null);
    try {
      const s = await call<ServerView>('servers:create', { name: name.trim(), type, mcVersion: mc, loaderVersion: loader || null, ramMb: ramGb * 1024, acceptEula: eula, discordWebhook: webhook.trim() || null });
      props.onCreated(s);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  const canNext = [true, !!mc, name.trim().length > 0 && name.trim().length <= 40 && webhookOk, eula && !!preview][step];

  return (
    <Dialog label={t('Nouveau serveur')} onClose={() => !busy && props.onClose()}>
        <h2>{t('Nouveau serveur')}</h2>
        <div className="steps">
          {[0, 1, 2, 3].map((i) => (
            <div key={i} className={i <= step ? 'done' : ''} />
          ))}
        </div>

        {error && (
          <div className="alert error">
            {error.message}
            <div className="hint">{error.hint}</div>
          </div>
        )}

        {step === 0 && (
          <>
            <h3>{t('1. Quel type de serveur ?')}</h3>
            <div className="types">
              {SERVER_TYPES.map((t) => (
                <button key={t} className={`type ${t === type ? 'sel' : ''}`} onClick={() => setType(t)}>
                  <b>{SERVER_TYPE_INFO[t].label}</b>
                  <span>{SERVER_TYPE_INFO[t].description}</span>
                </button>
              ))}
            </div>
          </>
        )}

        {step === 1 && (
          <>
            <h3>{t('2. Quelle version de Minecraft ?')}</h3>
            {!versions && !error && <div className="muted">{t('Chargement des versions depuis la source officielle…')}</div>}
            {versions && (
              <>
                <label>{t('Version de Minecraft (les joueurs doivent avoir la même)')}</label>
                <select value={mc} onChange={(e) => setMc(e.target.value)}>
                  {versions.map((v) => (
                    <option key={v.id} value={v.id}>
                      {v.id}
                      {v.note ? ` (${v.note})` : ''}
                    </option>
                  ))}
                </select>
                {LOADER_LABEL[type] && (
                  <>
                    <label>{LOADER_LABEL[type]}</label>
                    <select value={loader} onChange={(e) => setLoader(e.target.value)} disabled={!loaders}>
                      <option value="">{t('Automatique (la plus récente stable)')}</option>
                      {(loaders ?? []).slice(0, 60).map((l) => (
                        <option key={l.id} value={l.id}>
                          {l.id}
                          {l.note ? ` (${l.note})` : l.stable ? '' : t(' (pas stable)')}
                        </option>
                      ))}
                    </select>
                    {loaders && loaders.length === 0 && <div className="alert warn" style={{ marginTop: 10 }}>{tj('Aucune version de {0} n\'existe pour Minecraft {1}. Choisis une autre version.', SERVER_TYPE_INFO[type].label, mc)}</div>}
                  </>
                )}
              </>
            )}
          </>
        )}

        {step === 2 && (
          <>
            <h3>{t('3. Nom et mémoire')}</h3>
            <label>{t('Nom du serveur')}</label>
            <input value={name} maxLength={40} onChange={(e) => setName(e.target.value)} />
            <label>{t('RAM attribuée :')}{' '}<b style={{ color: 'var(--text)' }}>{ramGb}{' '}{t('Go')}</b>
            </label>
            <input type="range" min={1} max={Math.floor(maxRam / 1024)} value={ramGb} onChange={(e) => setRamGb(Number(e.target.value))} />
            <div className="muted small">{t('2 à 4 Go pour Vanilla ou Paper, 6 Go ou plus pour un serveur moddé.')}</div>
            <label>{t('Webhook Discord (facultatif)')}</label>
            <input type="password" autoComplete="off" spellCheck={false} placeholder="https://discord.com/api/webhooks/…" value={webhook} onChange={(e) => setWebhook(e.target.value)} />
            <div className={webhookOk ? 'muted small' : 'small'} style={webhookOk ? undefined : { color: 'var(--bad, #d36b5f)' }}>
              {webhookOk
                ? t('Ce serveur enverra ses notifications (joueurs connectés, serveur allumé ou arrêté) dans ce salon. Modifiable plus tard dans l\'onglet Aperçu.')
                : t('Adresse de webhook Discord invalide.')}
            </div>
          </>
        )}

        {step === 3 && (
          <>
            <h3>{t('4. Vérification et EULA')}</h3>
            <div className="card">
              <div>
                <b>{name.trim()}</b>, {SERVER_TYPE_INFO[type].label} {mc}
                {preview?.loaderVersion ? ` (${preview.loaderVersion})` : ''}
              </div>
              <div className="muted small">{tj('{0} Go de RAM, Java {1} (installé automatiquement depuis Eclipse Adoptium, empreinte vérifiée)', ramGb, preview ? preview.javaMajor : '…')}</div>
            </div>
            {!preview && !error && <div className="muted">{t('Vérification des fichiers officiels…')}</div>}
            {preview && preview.warnings.length > 0 && (
              <div className="alert warn">
                <b>{t('À savoir avant d\'installer :')}</b>
                <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
                  {preview.warnings.map((w) => (
                    <li key={w}>{w}</li>
                  ))}
                </ul>
              </div>
            )}
            <div className="card">
              <div style={{ marginBottom: 8 }}>{t('Pour faire tourner un serveur Minecraft, tu dois accepter le contrat de licence utilisateur final (EULA) de Mojang/Microsoft.')}</div>
              <button onClick={() => void call('app:openEula').catch(props.notifyError)}>{t('Lire l\'EULA (ouvre ton navigateur)')}</button>
              <label className="row" style={{ color: 'var(--text)', fontSize: 14, marginTop: 12 }}>
                <input type="checkbox" style={{ width: 'auto' }} checked={eula} onChange={(e) => setEula(e.target.checked)} />{t('J\'ai lu et j\'accepte l\'EULA de Minecraft.')}</label>
            </div>
            {busy && (
              <div style={{ marginTop: 12 }}>
                <div className="small">{prog?.step ?? t('Préparation…')}</div>
                <ProgressBar ratio={prog?.ratio ?? null} />
              </div>
            )}
          </>
        )}

        <div className="actions">
          <button className="ghost" onClick={props.onClose} disabled={busy}>{t('Annuler')}</button>
          {step > 0 && (
            <button onClick={() => { setError(null); setStep(step - 1); }} disabled={busy}>{t('Retour')}</button>
          )}
          {step < 3 && (
            <button className="primary" disabled={!canNext} onClick={() => setStep(step + 1)}>{t('Suivant')}</button>
          )}
          {step === 3 && (
            <button className="primary" disabled={!canNext || busy} onClick={() => void create()}>
              {busy ? t('Installation…') : t('Créer le serveur')}
            </button>
          )}
        </div>
    </Dialog>
  );
}
