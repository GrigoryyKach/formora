// Draws the app icon (arrows turning into each other in a rounded square) and writes PNG and ICO files.
// Run: node tools/make-icon.mjs
import { Resvg } from '@resvg/resvg-js';
import { mkdirSync, writeFileSync } from 'node:fs';

const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect x="16" y="16" width="224" height="224" rx="56" fill="#ee7f48"/>
  <g fill="none" stroke="#141415" stroke-width="16" stroke-linecap="round" stroke-linejoin="round">
    <path d="M64 92h128"/><path d="M160 60l32 32-32 32"/>
    <path d="M192 164H64"/><path d="M96 132l-32 32 32 32"/>
  </g>
</svg>`;

const png = (size) => new Resvg(svg, { fitTo: { mode: 'width', value: size } }).render().asPng();

mkdirSync('src-tauri/icons', { recursive: true });
mkdirSync('assets', { recursive: true });
writeFileSync('assets/icon.svg', svg);
writeFileSync('assets/icon.png', png(512));
writeFileSync('src-tauri/icons/icon.png', png(512));
writeFileSync('src-tauri/icons/32x32.png', png(32));
writeFileSync('src-tauri/icons/128x128.png', png(128));
writeFileSync('src-tauri/icons/128x128@2x.png', png(256));

// ICO with PNG-compressed images
const sizes = [16, 24, 32, 48, 64, 128, 256];
const imgs = sizes.map((s) => png(s));
const head = Buffer.alloc(6 + 16 * sizes.length);
head.writeUInt16LE(0, 0); head.writeUInt16LE(1, 2); head.writeUInt16LE(sizes.length, 4);
let off = head.length;
sizes.forEach((s, i) => {
  const o = 6 + i * 16;
  head[o] = s === 256 ? 0 : s; head[o + 1] = s === 256 ? 0 : s; head[o + 2] = 0; head[o + 3] = 0;
  head.writeUInt16LE(1, o + 4); head.writeUInt16LE(32, o + 6);
  head.writeUInt32LE(imgs[i].length, o + 8); head.writeUInt32LE(off, o + 12);
  off += imgs[i].length;
});
writeFileSync('src-tauri/icons/icon.ico', Buffer.concat([head, ...imgs]));
console.log('icons written');
