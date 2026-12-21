import { test } from 'node:test';
import assert from 'node:assert/strict';
import { setLang, t, tj } from '../../shared/i18n';
import { DICT } from '../../shared/i18n-dict';

test('traduction : une condition fausse ou absente n\'affiche jamais « false » ni « undefined »', () => {
  setLang('fr');
  assert.equal(t('a{0}b{1}c{2}', false, undefined, null), 'abc');
  assert.equal(tj('a{0}', false), 'a');
  assert.equal(t('{0} jour(s)', 0), '0 jour(s)');
});

test('traduction : textes de l\'aperçu traduits en anglais', () => {
  setLang('en');
  assert.equal(t('jamais'), 'never');
  assert.equal(t('RAM utilisée par ce serveur (sur {0} Go attribués)', 4), 'RAM used by this server (out of 4 GB assigned)');
  setLang('fr');
});

test('français : vouvoiement partout, avec les mêmes emplacements {0}', () => {
  setLang('fr');
  const fr = DICT.fr!;
  assert.equal(t('Réessaie.'), 'Réessayez.');
  assert.equal(t('Enregistrer'), 'Enregistrer');
  const holes = (s: string) => (s.match(/\{\d\}/g) ?? []).sort().join();
  const familiar = /(^|[^\p{L}])(tu|te|toi|ton|ta|tes)(?=$|[^\p{L}])/iu;
  for (const key of Object.keys(DICT.en!)) {
    const v = fr[key] ?? key;
    assert.equal(holes(v), holes(key), key);
    assert.ok(!familiar.test(v), `tutoiement : ${v}`);
  }
});
