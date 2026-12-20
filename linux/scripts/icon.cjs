// Génère build/icon.png (512) et build/icon.ico (16→256) à partir de build/logo.svg (logo LocalChunk).
// Usage : npx electron scripts/icon.cjs
const { app, BrowserWindow, nativeImage } = require('electron');
const fs = require('fs'), path = require('path');
const svgFile = path.join(__dirname, '..', 'build', 'logo.svg');
const outDir = path.join(__dirname, '..', 'build');
app.whenReady().then(async () => {
  const svg = fs.readFileSync(svgFile, 'utf8');
  const w = new BrowserWindow({ width: 512, height: 512, show: false });
  await w.loadURL('data:text/html,' + encodeURIComponent('<canvas id=c width=512 height=512></canvas>'));
  const url = await w.webContents.executeJavaScript(`new Promise((ok) => { const i = new Image(); i.onload = () => { const c = document.getElementById('c'), x = c.getContext('2d'); x.imageSmoothingQuality = 'high'; x.drawImage(i, 0, 0, 512, 512); ok(c.toDataURL('image/png')); }; i.src = 'data:image/svg+xml;base64,${Buffer.from(svg).toString('base64')}'; })`);
  const img = nativeImage.createFromDataURL(url);
  fs.mkdirSync(outDir, { recursive: true });
  fs.writeFileSync(path.join(outDir, 'icon.png'), img.toPNG());
  const sizes = [16, 24, 32, 48, 64, 128, 256];
  const pngs = sizes.map((s) => img.resize({ width: s, height: s, quality: 'best' }).toPNG());
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2); head.writeUInt16LE(sizes.length, 4);
  let off = head.length;
  sizes.forEach((s, i) => { const e = 6 + 16 * i; head.writeUInt8(s === 256 ? 0 : s, e); head.writeUInt8(s === 256 ? 0 : s, e + 1); head.writeUInt16LE(1, e + 4); head.writeUInt16LE(32, e + 6); head.writeUInt32LE(pngs[i].length, e + 8); head.writeUInt32LE(off, e + 12); off += pngs[i].length; });
  fs.writeFileSync(path.join(outDir, 'icon.ico'), Buffer.concat([head, ...pngs]));
  console.log('ok');
  app.quit();
});
