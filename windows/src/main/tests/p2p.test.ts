import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { CODE_RE, deriveFromCode, generateCode, makeLink, normalizeCode, parseInvite, proof, proofOk } from '../p2p/protocol';
import { mavenPath } from '../core/versions';

test('P2P : codes générés au format XXXX-XXXX, sans caractère ambigu, tous différents', () => {
  const seen = new Set<string>();
  for (let i = 0; i < 2000; i++) {
    const c = generateCode();
    assert.match(c, CODE_RE);
    assert.doesNotMatch(c, /[ILOU]/);
    seen.add(c);
  }
  assert.equal(seen.size, 2000);
});

test('P2P : saisie tolérante, mais rien d\'autre', () => {
  assert.equal(normalizeCode(' ab12 cd34 '), 'AB12-CD34');
  assert.equal(normalizeCode('o1il-0000'), '0111-0000');
  for (const bad of ['', 'ABC-DEF', 'ABCD-EFGH-1', 'ABCD/EFGH', 'ÀBCD-EFGH', 'x'.repeat(100), 'ABCD-EFGU']) assert.equal(normalizeCode(bad), null, bad);
});

test('P2P : liens valides acceptés, liens piégés refusés', () => {
  const key = randomBytes(32).toString('hex');
  const inv = parseInvite(makeLink(key, 'AB12-CD34', 'Mon <script> serveur'));
  assert.deepEqual(inv, { serverKey: key, code: 'AB12-CD34', name: 'Mon script serveur' });
  assert.deepEqual(parseInvite('ab12-cd34'), { serverKey: null, code: 'AB12-CD34', name: null });
  for (const bad of [
    `https://join?s=${key}&c=AB12-CD34`,
    `localchunk://evil?s=${key}&c=AB12-CD34`,
    `localchunk://join?s=${key.slice(2)}&c=AB12-CD34`,
    `localchunk://join?s=${key}&c=ABCD`,
    `localchunk://join?s=${key}&c=AB12-CD34&x=${'a'.repeat(500)}`,
    'javascript:alert(1)',
  ]) assert.equal(parseInvite(bad), null, bad);
});

test('P2P : preuve liée au code, au rôle et aux deux clés', async () => {
  const a = await deriveFromCode('AB12-CD34');
  const b = await deriveFromCode('AB12-CD35');
  assert.notDeepEqual(a.topic, b.topic);
  assert.notDeepEqual(a.topic, a.authKey);
  const s = randomBytes(32);
  const c = randomBytes(32);
  const p = proof(a.authKey, 'client', s, c);
  assert.ok(proofOk(p, p));
  assert.ok(!proofOk(p, proof(b.authKey, 'client', s, c)), 'autre code');
  assert.ok(!proofOk(p, proof(a.authKey, 'server', s, c)), 'autre rôle (pas de réflexion)');
  assert.ok(!proofOk(p, proof(a.authKey, 'client', s, randomBytes(32))), 'autre invité (pas de rejeu)');
  assert.ok(!proofOk(p, 'zz'), 'format');
});

test('Fabric : chemins Maven sûrs uniquement', () => {
  assert.equal(mavenPath('net.fabricmc:fabric-loader:0.20.1'), 'net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar');
  for (const bad of ['a:b', '..:b:c', 'a:b:../../x', 'a/b:c:d', 'a:b:c:d:e', 'a:b:c\\d']) assert.throws(() => mavenPath(bad), bad);
});

test('P2P: authentication failures do not lock out other identities', async () => {
  const { P2PHost } = await import('../p2p/host');
  const host = new P2PHost({ log: () => undefined } as unknown as ConstructorParameters<typeof P2PHost>[0]);
  const h = host as unknown as { failed(key: string, reason: string): void; isBlocked(key: string): boolean };
  for (let i = 0; i < 20; i++) h.failed('peer-a', 'test');
  assert.equal(h.isBlocked('peer-a'), true);
  assert.equal(h.isBlocked('peer-b'), false);
});
