// Génère build/icon.png (512) et build/icon.ico (16→256) : logo original LocalChunk (cube « chunk » isométrique).
// Usage : npx electron scripts/icon.cjs
const { app, BrowserWindow } = require('electron');
const fs = require('fs');
const path = require('path');
const draw = `
const c=document.getElementById('c'),x=c.getContext('2d');
const P=(pts)=>{x.beginPath();pts.forEach((p,i)=>i?x.lineTo(p[0],p[1]):x.moveTo(p[0],p[1]));x.closePath();};
const G=(x0,y0,x1,y1,stops)=>{const g=x.createLinearGradient(x0,y0,x1,y1);stops.forEach(([o,col])=>g.addColorStop(o,col));return g;};
// Variation déterministe par case (aspect « matière », pas un aplat).
let seed=7;const rnd=()=>{seed=(seed*16807)%2147483647;return seed/2147483647;};
const shade=(hex,f)=>{const n=parseInt(hex.slice(1),16);const ch=(v)=>Math.max(0,Math.min(255,Math.round(v*f)));return 'rgb('+ch(n>>16)+','+ch((n>>8)&255)+','+ch(n&255)+')';};
// Fond : tuile ardoise arrondie, éclairée par le haut.
x.beginPath();x.roundRect(16,16,480,480,96);x.fillStyle=G(0,16,0,496,[[0,'#3a4152'],[1,'#1c2029']]);x.fill();
x.save();x.clip();x.strokeStyle='rgba(255,255,255,0.08)';x.lineWidth=4;x.beginPath();x.roundRect(18,18,476,476,94);x.stroke();x.restore();
const cx=256,top=112,s=56,h=160;const T=(i,j)=>[cx+(i-j)*s, top+(i+j)*s/2];
// Ombre portée douce sous le cube.
x.save();x.beginPath();x.roundRect(16,16,480,480,96);x.clip();x.filter='blur(14px)';x.fillStyle='rgba(0,0,0,0.45)';x.beginPath();x.ellipse(256,T(3,3)[1]+h+4,150,22,0,0,7);x.fill();x.restore();
// Dessus : vert-de-gris naturel, chaque case légèrement différente, avec biseau.
for(let i=0;i<3;i++)for(let j=0;j<3;j++){const f=0.92+rnd()*0.16-(i+j)*0.025;P([T(i,j),T(i+1,j),T(i+1,j+1),T(i,j+1)]);x.fillStyle=shade('#6fae96',f);x.fill();
 x.strokeStyle='rgba(255,255,255,0.18)';x.lineWidth=2;x.beginPath();x.moveTo(...T(i,j+1));x.lineTo(...T(i,j));x.lineTo(...T(i+1,j));x.stroke();
 x.strokeStyle='rgba(0,0,0,0.16)';x.beginPath();x.moveTo(...T(i+1,j));x.lineTo(...T(i+1,j+1));x.lineTo(...T(i,j+1));x.stroke();}
// Faces latérales : ardoise (gauche, à l'ombre) et cuivre (droite, éclairée), 3 niveaux, assombries vers le bas.
const face=(A,B,col,base)=>{for(let k=0;k<3;k++)for(let t=0;t<3;t++){const a0=[A[0]+(B[0]-A[0])*t/3,A[1]+(B[1]-A[1])*t/3],a1=[A[0]+(B[0]-A[0])*(t+1)/3,A[1]+(B[1]-A[1])*(t+1)/3];
 const y0=k*h/3,y1=(k+1)*h/3;P([[a0[0],a0[1]+y0],[a1[0],a1[1]+y0],[a1[0],a1[1]+y1],[a0[0],a0[1]+y1]]);x.fillStyle=shade(col,base*(0.94+rnd()*0.12)*(1-k*0.07));x.fill();
 x.strokeStyle='rgba(0,0,0,0.20)';x.lineWidth=2;x.stroke();}};
face(T(0,3),T(3,3),'#5d6880',0.95);face(T(3,3),T(3,0),'#c07a45',1.0);
// Occlusion : léger dégradé sombre en bas des faces.
P([T(0,3),T(3,3),T(3,0),[T(3,0)[0],T(3,0)[1]+h],[T(3,3)[0],T(3,3)[1]+h],[T(0,3)[0],T(0,3)[1]+h]]);x.fillStyle=G(0,T(0,3)[1],0,T(3,3)[1]+h,[[0,'rgba(0,0,0,0)'],[1,'rgba(0,0,0,0.22)']]);x.fill();
// Contours et arête avant éclairée.
x.lineJoin='round';x.strokeStyle='#15181f';x.lineWidth=6;
P([T(0,0),T(3,0),[T(3,0)[0],T(3,0)[1]+h],[T(3,3)[0],T(3,3)[1]+h],[T(0,3)[0],T(0,3)[1]+h],T(0,3)]);x.stroke();
x.beginPath();x.moveTo(...T(0,3));x.lineTo(...T(3,3));x.lineTo(...T(3,0));x.stroke();
x.strokeStyle='rgba(255,236,210,0.35)';x.lineWidth=3;x.beginPath();x.moveTo(T(3,3)[0]+1,T(3,3)[1]+5);x.lineTo(T(3,3)[0]+1,T(3,3)[1]+h-8);x.stroke();
// Liaison P2P discrète : arc sobre et deux points.
x.strokeStyle='rgba(225,232,240,0.85)';x.lineWidth=6;x.lineCap='round';
x.beginPath();x.moveTo(134,120);x.quadraticCurveTo(256,10,378,120);x.stroke();
for(const [px,py] of [[134,120],[378,120]]){x.beginPath();x.arc(px,py,14,0,7);x.fillStyle='#e6ebf2';x.fill();x.beginPath();x.arc(px,py,7,0,7);x.fillStyle='#4f8f78';x.fill();}
`;
app.whenReady().then(async () => {
  const w = new BrowserWindow({ width: 512, height: 512, show: false });
  await w.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent('<body style="margin:0;background:transparent"><canvas id=c width=512 height=512></canvas></body>'));
  await new Promise((r) => setTimeout(r, 400));
  await w.webContents.executeJavaScript(`{${draw}}`);
  const { nativeImage } = require('electron');
  const img = nativeImage.createFromDataURL(await w.webContents.executeJavaScript("document.getElementById('c').toDataURL('image/png')"));
  const out = path.join(__dirname, '..', 'build');
  fs.writeFileSync(path.join(out, 'icon.png'), img.resize({ width: 512, height: 512 }).toPNG());
  const sizes = [16, 24, 32, 48, 64, 128, 256];
  const pngs = sizes.map((s) => img.resize({ width: s, height: s, quality: 'best' }).toPNG());
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(0, 0); head.writeUInt16LE(1, 2); head.writeUInt16LE(sizes.length, 4);
  let off = head.length;
  sizes.forEach((s, i) => {
    const e = 6 + 16 * i;
    head.writeUInt8(s === 256 ? 0 : s, e); head.writeUInt8(s === 256 ? 0 : s, e + 1);
    head.writeUInt16LE(1, e + 4); head.writeUInt16LE(32, e + 6);
    head.writeUInt32LE(pngs[i].length, e + 8); head.writeUInt32LE(off, e + 12);
    off += pngs[i].length;
  });
  fs.writeFileSync(path.join(out, 'icon.ico'), Buffer.concat([head, ...pngs]));
  console.log('icônes écrites');
  app.quit();
});
