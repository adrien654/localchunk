import { test } from 'node:test';
import assert from 'node:assert/strict';
import { findForbiddenTunnels, isValidSecret, parseDestination } from '../core/playit';

test('playit : destinations de tunnel', () => {
  assert.deepEqual(parseDestination('127.0.0.1:25565'), { host: '127.0.0.1', port: 25565 });
  assert.deepEqual(parseDestination('[::1]:25566'), { host: '::1', port: 25566 });
  assert.equal(parseDestination('pas une adresse'), null);
  assert.equal(parseDestination('127.0.0.1:99999'), null);
});

test('playit : seuls les tunnels vers un serveur en mode playit sur ce PC sont acceptés', () => {
  const allowed = new Set([25565]);
  const t = (destination: string) => ({ display_address: 'x.joinmc.link', destination });
  assert.deepEqual(findForbiddenTunnels([t('127.0.0.1:25565'), t('localhost:25565')], allowed), []);
  assert.equal(findForbiddenTunnels([t('127.0.0.1:3389')], allowed).length, 1, 'bureau à distance');
  assert.equal(findForbiddenTunnels([t('192.168.1.10:25565')], allowed).length, 1, 'autre machine du réseau');
  assert.equal(findForbiddenTunnels([t('127.0.0.1:25566')], allowed).length, 1, 'serveur pas en mode playit');
  assert.equal(findForbiddenTunnels([t('n importe quoi')], allowed).length, 1);
});

test('playit : format de clé', () => {
  assert.ok(isValidSecret('a'.repeat(64)));
  assert.ok(!isValidSecret('secret_key = "abc"'));
  assert.ok(!isValidSecret('zz'.repeat(32)));
  assert.ok(!isValidSecret(''));
});
