import { useEffect, useState } from 'react';
import type { AppInfo, ProgressEvent, ServerType, ServerView, VersionOption } from '../shared/types';
import { SERVER_TYPES, SERVER_TYPE_INFO } from '../shared/types';
import { call, errorText } from './api';
import type { NotifyError } from './App';
import { ProgressBar } from './ServerPanel';

interface Preview {
  javaMajor: number;
  loaderVersion: string | null;
  warnings: string[];
  mode: 'jar' | 'installer';
}

const LOADER_LABEL: Record<ServerType, string | null> = {
  vanilla: null,
  paper: 'Build Paper',
  purpur: 'Build Purpur',
  fabric: 'Version de Fabric Loader',
  forge: 'Version de Forge',
  neoforge: 'Version de NeoForge',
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
  const [name, setName] = useState('Mon serveur');
  const [ramGb, setRamGb] = useState(Math.min(4, Math.floor(maxRam / 1024)));
  const [preview, setPreview] = useState<Preview | null>(null);
  const [eula, setEula] = useState(false);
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
      const s = await call<ServerView>('servers:create', { name: name.trim(), type, mcVersion: mc, loaderVersion: loader || null, ramMb: ramGb * 1024, acceptEula: eula });
      props.onCreated(s);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  const canNext = [true, !!mc, name.trim().length > 0 && name.trim().length <= 40, eula && !!preview][step];

  return (
    <div className="overlay">
      <div className="modal">
        <h2>Nouveau serveur</h2>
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
            <h3>1. Quel type de serveur ?</h3>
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
            <h3>2. Quelle version de Minecraft ?</h3>
            {!versions && !error && <div className="muted">Chargement des versions depuis la source officielle…</div>}
            {versions && (
              <>
                <label>Version de Minecraft (les joueurs doivent avoir la même)</label>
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
                      <option value="">Automatique (la plus récente stable)</option>
                      {(loaders ?? []).slice(0, 60).map((l) => (
                        <option key={l.id} value={l.id}>
                          {l.id}
                          {l.note ? ` (${l.note})` : l.stable ? '' : ' (pas stable)'}
                        </option>
                      ))}
                    </select>
                    {loaders && loaders.length === 0 && <div className="alert warn" style={{ marginTop: 10 }}>Aucune version de {SERVER_TYPE_INFO[type].label} n'existe pour Minecraft {mc}. Choisis une autre version.</div>}
                  </>
                )}
              </>
            )}
          </>
        )}

        {step === 2 && (
          <>
            <h3>3. Nom et mémoire</h3>
            <label>Nom du serveur</label>
            <input value={name} maxLength={40} onChange={(e) => setName(e.target.value)} />
            <label>
              RAM attribuée : <b style={{ color: 'var(--text)' }}>{ramGb} Go</b>
            </label>
            <input type="range" min={1} max={Math.floor(maxRam / 1024)} value={ramGb} onChange={(e) => setRamGb(Number(e.target.value))} />
            <div className="muted small">
              2 à 4 Go pour Vanilla ou Paper, 6 Go ou plus pour un serveur moddé.
            </div>
          </>
        )}

        {step === 3 && (
          <>
            <h3>4. Vérification et EULA</h3>
            <div className="card">
              <div>
                <b>{name.trim()}</b>, {SERVER_TYPE_INFO[type].label} {mc}
                {preview?.loaderVersion ? ` (${preview.loaderVersion})` : ''}
              </div>
              <div className="muted small">
                {ramGb} Go de RAM, Java {preview ? preview.javaMajor : '…'} (installé automatiquement depuis Eclipse Adoptium, empreinte vérifiée)
              </div>
            </div>
            {!preview && !error && <div className="muted">Vérification des fichiers officiels…</div>}
            {preview && preview.warnings.length > 0 && (
              <div className="alert warn">
                <b>À savoir avant d'installer :</b>
                <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
                  {preview.warnings.map((w) => (
                    <li key={w}>{w}</li>
                  ))}
                </ul>
              </div>
            )}
            <div className="card">
              <div style={{ marginBottom: 8 }}>
                Pour faire tourner un serveur Minecraft, tu dois accepter le contrat de licence utilisateur final (EULA) de Mojang/Microsoft.
              </div>
              <button onClick={() => void call('app:openEula').catch(props.notifyError)}>Lire l'EULA (ouvre ton navigateur)</button>
              <label className="row" style={{ color: 'var(--text)', fontSize: 14, marginTop: 12 }}>
                <input type="checkbox" style={{ width: 'auto' }} checked={eula} onChange={(e) => setEula(e.target.checked)} />
                J'ai lu et j'accepte l'EULA de Minecraft.
              </label>
            </div>
            {busy && (
              <div style={{ marginTop: 12 }}>
                <div className="small">{prog?.step ?? 'Préparation…'}</div>
                <ProgressBar ratio={prog?.ratio ?? null} />
              </div>
            )}
          </>
        )}

        <div className="actions">
          <button className="ghost" onClick={props.onClose} disabled={busy}>
            Annuler
          </button>
          {step > 0 && (
            <button onClick={() => setStep(step - 1)} disabled={busy}>
              Retour
            </button>
          )}
          {step < 3 && (
            <button className="primary" disabled={!canNext} onClick={() => setStep(step + 1)}>
              Suivant
            </button>
          )}
          {step === 3 && (
            <button className="primary" disabled={!canNext || busy} onClick={() => void create()}>
              {busy ? 'Installation…' : 'Créer le serveur'}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
