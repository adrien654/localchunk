// Doit être le premier import de l'interface : fixe la langue avant que les autres modules calculent leurs textes.
import { getLang, isRtl, setLang } from '../shared/i18n';

setLang((window as unknown as { api?: { lang?: unknown } }).api?.lang);
document.documentElement.lang = getLang();
document.documentElement.dir = isRtl() ? 'rtl' : 'ltr';
