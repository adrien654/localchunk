import { getLang, LANGS, LANG_NAMES, isLang } from '../shared/i18n';
import { t } from '../shared/i18n';

/** Choix de la langue : enregistrée par l'app, puis l'interface se recharge (les serveurs continuent de tourner). */
export function LanguagePicker(props: { invoke: (channel: 'app:setLang', payload: { lang: string }) => Promise<unknown>; onError?: (e: unknown) => void; compact?: boolean }) {
  return (
    <label className={props.compact ? 'lang-picker compact' : 'lang-picker'}>
      <span aria-hidden="true">🌐</span>
      {!props.compact && <span className="grow small">{t('Langue de l\'application')}</span>}
      <select
        aria-label={t('Langue')}
        value={getLang()}
        onChange={(e) => {
          const lang = e.target.value;
          if (!isLang(lang)) return;
          void props.invoke('app:setLang', { lang }).then(() => location.reload(), props.onError);
        }}
      >
        {LANGS.map((l) => (
          <option key={l} value={l} lang={l}>
            {LANG_NAMES[l]}
          </option>
        ))}
      </select>
    </label>
  );
}
