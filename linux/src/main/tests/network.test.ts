import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as path from 'node:path';
import { ensureFirewallRule, isPrivateIPv4, ruleName } from '../core/network';
import { secureDefaults } from '../core/properties';

test('IP privées reconnues', () => {
  for (const ip of ['192.168.1.20', '10.0.0.5', '172.16.0.1', '172.31.255.254']) assert.ok(isPrivateIPv4(ip), ip);
  for (const ip of ['8.8.8.8', '172.32.0.1', '127.0.0.1', '169.254.1.1', '192.169.0.1', 'abc']) assert.ok(!isPrivateIPv4(ip), ip);
});

test('pare-feu : nom de règle seulement à partir d\'un UUID', () => {
  assert.equal(ruleName('0b1c2d3e-0000-4000-8000-000000000001'), 'LocalChunk-0b1c2d3e-0000-4000-8000-000000000001');
  assert.throws(() => ruleName('x" dir=out action=allow'));
});

test('pare-feu : valeurs dangereuses refusées AVANT toute demande administrateur', async () => {
  const runtimes = 'C:\\Users\\X\\AppData\\Roaming\\LocalChunk Serveur\\runtimes';
  const id = '0b1c2d3e-0000-4000-8000-000000000001';
  const good = path.join(runtimes, 'java-25', 'jdk', 'bin', 'java.exe');
  await assert.rejects(ensureFirewallRule(id, 80, good, runtimes), /port/);
  await assert.rejects(ensureFirewallRule(id, 25565, 'C:\\Windows\\System32\\cmd.exe', runtimes), /java/);
  await assert.rejects(ensureFirewallRule(id, 25565, path.join(runtimes, "java-25', 'x", 'bin', 'java.exe'), runtimes), /java/);
  await assert.rejects(ensureFirewallRule('pas-un-uuid', 25565, good, runtimes));
});

test('mode réseau → adresse d\'écoute', () => {
  assert.equal(secureDefaults(25565, 'localhost')['server-ip'], '127.0.0.1');
  assert.equal(secureDefaults(25565, 'lan')['server-ip'], '');
  assert.equal(secureDefaults(25565, 'lan')['enable-rcon'], 'false');
  assert.equal(secureDefaults(25565, 'lan')['online-mode'], 'true');
});
