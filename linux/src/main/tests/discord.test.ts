import { test } from 'node:test';
import assert from 'node:assert/strict';
import { assertWebhookUrl, DiscordNotifier, escapeMd, isWebhookUrl, maskWebhook } from '../core/discord';

const GOOD = 'https://discord.com/api/webhooks/123456789012345678/' + 'a'.repeat(68);

test('webhook : seules les URL Discord officielles sont acceptées', () => {
  assert.equal(isWebhookUrl(GOOD), true);
  assert.equal(isWebhookUrl(GOOD.replace('discord.com', 'discordapp.com')), true);
  assert.equal(isWebhookUrl(GOOD.replace('https', 'http')), false);
  assert.equal(isWebhookUrl(GOOD.replace('discord.com', 'evil.com')), false);
  assert.equal(isWebhookUrl(GOOD.replace('discord.com', 'discord.com.evil.com')), false);
  assert.equal(isWebhookUrl(GOOD + '?wait=true'), false);
  assert.throws(() => assertWebhookUrl('https://example.com/x'));
});

test('webhook : le jeton n\'apparaît jamais dans la forme affichée', () => {
  const m = maskWebhook(GOOD);
  assert.ok(m.includes('123456789012345678'));
  assert.ok(!m.includes('aaaa'));
});

test('webhook : la mise en forme Discord est neutralisée dans les noms', () => {
  assert.equal(escapeMd('**Gros** _serveur_'), '\\*\\*Gros\\*\\* \\_serveur\\_');
});

test('webhook : envoi sans mention possible, file limitée', async () => {
  const sent: string[] = [];
  const n = new DiscordNotifier(() => undefined, async (_u, body) => {
    sent.push(body);
    return 204;
  }, 0);
  for (let i = 0; i < 50; i++) n.post(GOOD, { description: `m${i}`, color: 1 }, 'srv');
  n.post('https://evil.com/x', { description: 'x', color: 1 }, 'srv');
  for (let i = 0; i < 100 && sent.length < 20; i++) await new Promise((r) => setTimeout(r, 10));
  await new Promise((r) => setTimeout(r, 50));
  assert.ok(sent.length >= 20 && sent.length <= 21, `envoyés : ${sent.length}`);
  const b = JSON.parse(sent[0]!);
  assert.deepEqual(b.allowed_mentions, { parse: [] });
  assert.equal(b.embeds[0].description, 'm0');
});

test('webhook : test renvoie une erreur claire si le webhook a été supprimé', async () => {
  const n = new DiscordNotifier(() => undefined, async () => 404, 0);
  await assert.rejects(() => n.test(GOOD, 'x'), /webhook/i);
});
