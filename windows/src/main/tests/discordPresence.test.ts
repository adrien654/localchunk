import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as fsp from 'node:fs/promises';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import { activity, decodeFrames, DiscordPresence, encodeFrame } from '../core/discordPresence';
import { rmrf } from '../core/fsSafe';

test('activité Discord : trames découpées, taille anormale refusée', () => {
  const two = Buffer.concat([encodeFrame(1, { a: 'é' }), encodeFrame(3, { b: 2 })]);
  const r = decodeFrames(two.subarray(0, two.length - 2));
  assert.deepEqual(r.frames, [{ op: 1, data: { a: 'é' } }]);
  assert.equal(decodeFrames(Buffer.concat([r.rest, two.subarray(two.length - 2)])).frames.length, 1);
  const bad = Buffer.alloc(8);
  bad.writeUInt32LE(0x7fffffff, 4);
  assert.throws(() => decodeFrames(bad));
});

test('activité Discord : rien de privé, seulement le temps, le logo et le site', () => {
  assert.deepEqual(Object.keys(activity(1)).sort(), ['assets', 'buttons', 'timestamps']);
});

test('activité Discord : poignée de main, activité envoyée, puis coupée et mémorisée quand on la désactive', async () => {
  const dir = await fsp.mkdtemp(path.join(os.tmpdir(), 'lc-presence-'));
  const pipe = process.platform === 'win32' ? `\\\\?\\pipe\\lc-test-${process.pid}` : path.join(dir, 's');
  const got: { op: number; data: any }[] = [];
  let closed!: () => void;
  const isClosed = new Promise<void>((r) => (closed = r));
  let sent!: () => void;
  const isSent = new Promise<void>((r) => (sent = r));
  const srv = net.createServer((c) => {
    c.on('error', () => undefined);
    c.on('close', () => closed());
    c.on('data', (d) => {
      got.push(...(decodeFrames(d as Buffer).frames as typeof got));
      if (got.length === 1) c.write(encodeFrame(1, { cmd: 'DISPATCH', evt: 'READY' }));
      if (got.length === 2) sent();
    });
  });
  await new Promise<void>((r) => srv.listen(pipe, r));
  const p = new DiscordPresence(dir, () => undefined, [`${pipe}-absent`, pipe]);
  try {
    assert.equal(p.isOn(), true);
    p.start();
    await isSent;
    assert.equal(got[0]!.data.client_id, '1584615605082918954');
    assert.equal(got[1]!.data.cmd, 'SET_ACTIVITY');
    p.setOn(false);
    await isClosed;
    assert.equal(new DiscordPresence(dir, () => undefined, []).isOn(), false);
  } finally {
    p.stop();
    srv.close();
    await rmrf(dir);
  }
});
