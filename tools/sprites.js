// Turns the owner's pictures into frames for the cat: node tools/sprites.js [sheet.png]
// Reads assets/новый курамыч, writes assets/cat.bin. Everything is baked at twice the size on the screen.
const zlib=require('zlib'),fs=require('fs');
const read=f=>{const b=fs.readFileSync(f);let p=8,w,h,ct,id=[];while(p<b.length){const n=b.readUInt32BE(p),t=b.toString('latin1',p+4,p+8),d=b.subarray(p+8,p+8+n);if(t==='IHDR'){w=d.readUInt32BE(0);h=d.readUInt32BE(4);if(d[8]!==8||d[9]!==6||d[12])throw Error('format '+d[8]+' '+d[9]+' '+d[12])}if(t==='IDAT')id.push(d);p+=12+n}
 const raw=zlib.inflateSync(Buffer.concat(id)),s=w*4,o=Buffer.alloc(s*h);for(let y=0;y<h;y++){const ft=raw[y*(s+1)];for(let x=0;x<s;x++){const v=raw[y*(s+1)+1+x],a=x>3?o[y*s+x-4]:0,u=y?o[(y-1)*s+x]:0,c=x>3&&y?o[(y-1)*s+x-4]:0;let q=0;if(ft===1)q=a;else if(ft===2)q=u;else if(ft===3)q=(a+u)>>1;else if(ft===4){const e=a+u-c,A=Math.abs(e-a),B=Math.abs(e-u),C=Math.abs(e-c);q=A<=B&&A<=C?a:B<=C?u:c}o[y*s+x]=v+q}}return{w,h,d:o}};
const write=(f,{w,h,d})=>{const crc=x=>{const b=Buffer.alloc(4);b.writeUInt32BE(zlib.crc32(x)>>>0);return b};const ch=(t,x)=>{const l=Buffer.alloc(4);l.writeUInt32BE(x.length);const y=Buffer.concat([Buffer.from(t),x]);return Buffer.concat([l,y,crc(y)])};const i=Buffer.alloc(13);i.writeUInt32BE(w,0);i.writeUInt32BE(h,4);i[8]=8;i[9]=6;const r=Buffer.alloc((w*4+1)*h);for(let y=0;y<h;y++)d.copy(r,y*(w*4+1)+1,y*w*4,(y+1)*w*4);fs.writeFileSync(f,Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),ch('IHDR',i),ch('IDAT',zlib.deflateSync(r,{level:9})),ch('IEND',Buffer.alloc(0))]))};
const W = 264, H = 240, DIR = 'assets/новый курамыч/', COLORS = 96;
const files = fs.readdirSync(DIR), load = (word) => read(DIR + files.find((f) => f.includes(word)));

/** Shrinks to the frame; only solid pixels count, so glow and fringes are gone. */
function shrink(src, k, cx, ground) {
  const out = blank(), at = (x, y) => (y * src.w + x) * 4;
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const x0 = cx + (x - W / 2) / k, y0 = ground + (y - H) / k, s = [0, 0, 0]; let n = 0, all = 0;
    for (let v = Math.floor(y0); v < y0 + 1 / k; v++) for (let u = Math.floor(x0); u < x0 + 1 / k; u++) {
      all++;
      if (u < 0 || v < 0 || u >= src.w || v >= src.h || src.d[at(u, v) + 3] < 200) continue;
      n++; for (let c = 0; c < 3; c++) s[c] += src.d[at(u, v) + c];
    }
    if (n * 2 > all) out.set([s[0] / n, s[1] / n, s[2] / n, 255], (y * W + x) * 4);
  }
  return specks(out);
}
const blank = () => new Uint8ClampedArray(W * H * 4);
/** Lone dots left from the background. */
function specks(p) {
  const seen = new Uint8Array(W * H);
  for (let i = 0; i < W * H; i++) if (p[i * 4 + 3] && !seen[i]) {
    const list = [i]; seen[i] = 1;
    for (let q = 0; q < list.length; q++) for (const d of [1, -1, W, -W]) { const j = list[q] + d; if (j >= 0 && j < W * H && !seen[j] && p[j * 4 + 3]) { seen[j] = 1; list.push(j); } }
    if (list.length < 9) for (const j of list) p[j * 4 + 3] = 0;
  }
  return p;
}
/** Every pixel is taken from where `from` says; null leaves it. */
const warp = (p, from) => { const o = blank(); for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) { let [u, v] = from(x, y) || [x, y]; u = Math.round(u); v = Math.round(v); if (u >= 0 && v >= 0 && u < W && v < H) o.set(p.subarray((v * W + u) * 4, (v * W + u) * 4 + 4), (y * W + x) * 4); } return o; };
const over = (a, b) => { const o = a.slice(); for (let i = 0; i < o.length; i += 4) if (b[i + 3]) o.set(b.subarray(i, i + 4), i); return o; };
const keep = (p, f) => { const o = p.slice(); for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) if (!f(x, y, o.subarray((y * W + x) * 4))) o[(y * W + x) * 4 + 3] = 0; return o; };
const move = (p, dx, dy) => warp(p, (x, y) => [x - dx, y - dy]);
const dot = (p, x, y, c, w = 2, h = 2) => { for (let v = y; v < y + h; v++) for (let u = x; u < x + w; u++) if (u >= 0 && v >= 0 && u < W && v < H) p.set([c >> 16, c >> 8 & 255, c & 255, 255], (v * W + u) * 4); };

// Where things are in the sitting pictures, in pixels of the frame.
const K = 0.195, sx = (x) => Math.round((x - 543) * K + W / 2), sy = (y) => Math.round((y - 1306) * K + H);
const sit = (word) => shrink(load(word), K, 543, 1306);
/** The chest goes up and down: rows above the belt move by d. */
const breathe = (p, d) => d ? warp(p, (x, y) => y < sy(960) ? [x, y - d] : null) : p;
const wag = (p, a) => warp(p, (x, y) => x > sx(818) && y > sy(900) && y < sy(1290) ? [sx(818) + (x - sx(818)) / (1 + a * Math.min(1, (sy(1290) - y) / 50)), y] : null);
const twitch = (p, d, x0 = 600, y1 = 300) => d ? warp(p, (x, y) => x > sx(x0) && y < sy(y1) ? [x - d * (sy(y1) - y) / 40, y] : null) : p;
const tap = (p, d) => { const paw = keep(p, (x, y) => x >= sx(606) && x <= sx(738) && y >= sy(1208)); return d ? over(keep(p, (x, y) => !(x >= sx(606) && x <= sx(738) && y >= H - d)), move(paw, 0, -d)) : p; };
/** Closed eyes: the face is drawn over them and a line is left. */
function shut(p, boxes) {
  const o = p.slice();
  for (const [x0, y0, x1, y1] of boxes) {
    const [a, b, c, d] = [sx(x0) - 1, sy(y0) - 1, sx(x1) + 1, sy(y1) + 1];
    for (let y = b; y <= d; y++) for (let x = a; x <= c; x++) { const t = (x - a) / (c - a); for (let k = 0; k < 3; k++) o[(y * W + x) * 4 + k] = p[(y * W + a - 1) * 4 + k] * (1 - t) + p[(y * W + c + 1) * 4 + k] * t; }
    for (let x = a + 1; x < c; x++) dot(o, x, Math.round(b + (d - b) * 0.55 + 3 * Math.sin((x - a) / (c - a) * Math.PI)), 0x3A2418, 1, 2);
  }
  return o;
}
const EYES = [[378, 398, 474, 478], [566, 396, 664, 476]];
const SIGNS = { z: ['11111', '00010', '00100', '01000', '11111'], '!': ['11', '11', '11', '00', '11'], '?': ['1110', '0011', '0110', '0000', '0110'] };
function sign(p, name, x, y, size, color) {
  const rows = SIGNS[name], cells = (f) => rows.forEach((r, j) => [...r].forEach((c, i) => c === '1' && f(x + i * size, y + j * size)));
  cells((a, b) => dot(p, a - 2, b - 2, 0xFFF9F0, size + 4, size + 4)); cells((a, b) => dot(p, a, b, color, size, size));
  return p;
}
const loop = (n, f) => Array.from({ length: n }, (_, i) => f(i, i / n * 2 * Math.PI));

const letter = sit('конвертом'), angry = sit('Сердитый'), heart = sit('сердечком');
const KS = 0.235, sleepy = shrink(load('Спящий'), KS, 747, 845);
const KF = 0.183, raging = shrink(load('Яростный'), KF, 545, 1330);
// Crossed paws under a calm face: he has nothing to show and sees nothing.
const lost = shut(over(keep(angry, (x, y) => y > sy(640)), keep(letter, (x, y) => y <= sy(640))), EYES);
const isHeart = (x, y) => y > sy(495) && y < sy(605) && (x < sx(246) || x > sx(783));
const hearts = keep(heart, isHeart), happy = keep(heart, (x, y) => !isHeart(x, y));
const hot = (c) => c[0] > 180 && c[2] < 60 && c[0] - c[2] > 150;
const fire = keep(raging, (x, y, c) => hot(c)), cat = keep(raging, (x, y, c) => !hot(c));
// The fire goes on behind the cat, so that no holes open at his edge when it moves.
let bed = fire; for (let i = 0; i < 6; i++) { const from = bed; bed = from.slice(); for (let y = 1; y < H - 1; y++) for (let x = 1; x < W - 1; x++) { const j = (y * W + x) * 4; if (from[j + 3] || !cat[j + 3]) continue; for (const d of [4, -4, W * 4, -W * 4]) if (from[j + d + 3]) { bed.set(from.subarray(j + d, j + d + 4), j); break; } } }
const wave = (t) => warp(bed, (x, y) => [x + 3 * Math.sin(y / 9 + t) * (1 - y / 300), y + 3 * Math.sin(x / 11 - t * 2) + 1]);

// Held by the scruff. There is no such picture, so he is put together: the head of the angry one with
// the eyes of the calm one, a stretched belly, and limbs drawn in squares of the same size and colours.
const RIM = [84, 54, 32], CELL = 8, HW = 1086, HH = 1448;
const hung = (kick) => {
  const angry = load('Сердитый'), calm = load('конвертом'), d = new Uint8ClampedArray(HW * HH * 4);
  const put = (x, y, c) => { if (x >= 0 && y >= 0 && x < HW && y < HH) d.set([c[0], c[1], c[2], 255], (y * HW + x) * 4); };
  const from = (src, x, y) => { const i = (Math.round(y) * HW + Math.round(x)) * 4; return src.d.subarray(i, i + 4); };
  const mix = (a, b, t) => [0, 1, 2].map((k) => a[k] + (b[k] - a[k]) * t);
  /** A part with a rim around it: `inside` says how deep a point is, in pixels, and `color` paints it. */
  const part = (inside, color, x0, y0, x1, y1) => {
    for (let y = y0 - y0 % CELL; y < y1; y += CELL) for (let x = x0 - x0 % CELL; x < x1; x += CELL) {
      const [a, b] = [x + CELL / 2, y + CELL / 2], deep = inside(a, b); if (deep <= 0) continue;
      const c = [[12, 0], [-12, 0], [0, 12], [0, -12]].some(([u, v]) => inside(a + u, b + v) <= 0) ? RIM : color(x + CELL / 2, y + CELL / 2, deep);
      for (let v = 0; v < CELL; v++) for (let u = 0; u < CELL; u++) put(x + u, y + v, c);
    }
  };
  /** A limb along points [x, y, radius]; `color` gets how far along it is, from 0 to 1. */
  const limb = (points, color) => {
    const near = (x, y) => { let best = [-1e9, 0, 0]; for (let i = 0; i + 1 < points.length; i++) { const [a, b] = [points[i], points[i + 1]], [dx, dy] = [b[0] - a[0], b[1] - a[1]], t = Math.max(0, Math.min(1, ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy))), px = x - a[0] - dx * t, py = y - a[1] - dy * t, deep = a[2] + (b[2] - a[2]) * t - Math.hypot(px, py); if (deep > best[0]) best = [deep, (i + t) / (points.length - 1), (px * dy - py * dx) > 0 ? 1 : -1]; } return best; };
    const xs = points.map((p) => p[0]), ys = points.map((p) => p[1]), r = Math.max(...points.map((p) => p[2])) + CELL;
    part((x, y) => near(x, y)[0], (x, y, deep) => color(near(x, y)[1], deep, near(x, y)[2], x, y), Math.floor(Math.min(...xs) - r), Math.floor(Math.min(...ys) - r), Math.max(...xs) + r, Math.max(...ys) + r);
  };
  const ORANGE = [246, 186, 128], STRIPE = [224, 152, 88], WHITE = [250, 230, 220], SHADE = [230, 207, 197];
  const fur = (at, side, deep) => Math.sin(at * 34) > 0.35 ? STRIPE : deep < 22 && side > 0 ? mix(ORANGE, STRIPE, 0.4) : ORANGE;
  const paw = (split) => (at, deep, side) => at < split ? (Math.sin(at * 30) > 0.5 ? STRIPE : ORANGE) : deep < 24 && side > 0 ? SHADE : WHITE;
  const toes = (x, y) => { for (const dx of [-14, 12]) for (let v = 0; v < 26; v++) for (let u = 0; u < 5; u++) put(Math.round(x + dx + u), Math.round(y + v), [176, 138, 118]); };

  // The tail hangs behind him and curls.
  limb([[600, 1010, 40], [680, 1050, 42], [730, 1110, 42], [750 + kick * 4, 1180, 40], [746 + kick * 12, 1240, 35], [716 + kick * 18, 1276, 28]], (at, deep, side) => fur(at, side, deep));
  // The belly: the rows of the sitting one, stretched and made narrower.
  const half = (y) => { const t = (y - 560) / 590; return t < 0 || t > 1 ? 0 : (120 + 56 * t) * Math.sqrt(Math.min(1, (1 - t) * 4)); };
  const hips = (y) => { let a = 522, b = 522; while (a > 0 && from(angry, a, y)[3] > 200 && !(from(angry, a, y)[0] < 120)) a--; while (b < HW && from(angry, b, y)[3] > 200 && !(from(angry, b, y)[0] < 120)) b++; return [a + 6, b - 6]; };
  part((x, y) => half(y) - Math.abs(x - 522), (x, y) => { const v = 900 + (y - 560) / 590 * 300, [a, b] = hips(Math.round(v)), u = (x - 522) / half(y); return from(angry, (a + b) / 2 + u * (b - a) / 2, v); }, 300, 560, 760, 1160);
  // Hind legs.
  for (const s of [-1, 1]) {
    const x = 522 + s * 104, k = kick * 10, up = s * kick * 8;
    limb([[x, 1040, 84], [x + s * 2, 1130, 66], [x + s * 2 + k, 1210 + up, 46], [x + s * 8 + k, 1258 + up, 49]], paw(0.36));
    toes(x + s * 8 + k, 1270 + up);
  }
  // Front paws hang in front of him.
  for (const s of [-1, 1]) {
    const x = 522 + s * 118, k = s * kick * 8;
    limb([[x + s * 4, 672, 56], [x + s * 10, 770, 50], [x - s * 6 - k, 850, 42], [x - s * 14 - k, 904, 45]], paw(0.42));
    toes(x - s * 14 - k, 914);
  }
  // The scruff somebody holds him by.
  limb([[522, 310, 140], [522, 250, 84], [522, 200, 42], [522, 164, 28]], (at, deep, side, x) => Math.abs(Math.sin((x - 522) / 15)) > 0.8 ? STRIPE : ORANGE);
  for (let y = 180; y < 655; y++) for (let x = 180; x < 870; x++) {
    const jaw = y < 600 || Math.abs(x - 522) < 178 - (y - 600) * 1.7;
    const c = from(angry, x, y); if (c[3] < 200 || !jaw || (y < 262 && Math.abs(x - 522) < 84)) continue;
    const eyes = x > 338 && x < 704 && y > 404 && y < 506; put(x, y, eyes ? from(calm, x, y - 14) : c);
  }
  return { w: HW, h: HH, d };
};
/** Swings around the hand: the lower, the further. */
const swing = (src, lean, k = 0.195) => {
  const o = { w: src.w, h: src.h, d: new Uint8ClampedArray(src.d.length) };
  for (let y = 0; y < src.h; y++) for (let x = 0; x < src.w; x++) {
    const [dx, dy] = [x - 522, y - 140], a = lean * (0.55 + 0.45 * Math.min(1, Math.max(0, dy) / 1100)), u = Math.round(522 + dx * Math.cos(a) - dy * Math.sin(a)), v = Math.round(140 + dx * Math.sin(a) + dy * Math.cos(a));
    if (u >= 0 && v >= 0 && u < src.w && v < src.h) o.d.set(src.d.subarray((v * src.w + u) * 4, (v * src.w + u) * 4 + 4), (y * src.w + x) * 4);
  }
  return shrink(o, k, 522, 140 + (H - 4) / k);
};
// In the order that `Stage::frame` counts on: seven leans from left to right, two positions of the paws in each.
const LEANS = [-3, -2, -1, 0, 1, 2, 3], hanging = [hung(-1), hung(1)];

const poses = {
  sleep: loop(20, (i, t) => {
    const f = 1 + 0.022 * (1 - Math.cos(t)) / 2, x0 = Math.round((700 - 747) * KS + W / 2), y0 = Math.round((700 - 845) * KS + H);
    const o = warp(sleepy, (x, y) => x > x0 && y < y0 ? [x, y0 - (y0 - y) / f] : null);
    for (let k = 0; k < 2; k++) { const p = (i / 20 + k / 2) % 1; if (p < 0.85) sign(o, 'z', Math.round(62 + p * 34) & ~1, Math.round(84 - p * 78) & ~1, p < 0.4 ? 2 : 4, 0x9A8C80); }
    return o;
  }),
  awake: loop(20, (i, t) => { let p = i === 9 ? shut(letter, EYES) : letter; p = twitch(p, [14, 16].includes(i) ? 3 : 0); return breathe(wag(p, 0.09 * Math.sin(t * 2)), i % 10 > 4 ? 2 : 0); }),
  nervous: loop(10, (i, t) => sign(move(breathe(wag(letter, 0.14 * Math.sin(t * 2)), i % 4 > 1 ? 2 : 0), i % 2 ? 2 : 0, 0), '!', 214, i % 4 > 1 ? 34 : 40, 6, 0xD9482B)),
  angry: loop(10, (i, t) => tap(breathe(wag(twitch(angry, i === 7 ? 3 : 0), 0.14 * Math.sin(t * 2)), i % 5 > 2 ? 2 : 0), i % 2 ? 5 : 0)),
  fury: loop(8, (i, t) => over(wave(t), move(cat, i % 2 ? 1 : -1, 0))),
  blind: loop(20, (i, t) => sign(twitch(breathe(wag(lost, 0.06 * Math.sin(t)), i % 10 > 4 ? 2 : 0), i === 12 ? 3 : 0), '?', 210, i % 10 > 4 ? 38 : 42, 6, 0xB87238)),
  happy: loop(10, (i, t) => over(move(wag(i === 6 ? shut(happy, EYES) : happy, 0.14 * Math.sin(t * 2)), 0, [0, -2, -4, -4, -2][i % 5]), move(hearts, 0, Math.round(5 * Math.sin(t)) - 6))),
  held: LEANS.flatMap((l) => hanging.map((p) => swing(p, l * 0.08))),
};

/** Median cut over the colours of the whole pose; 0 is empty. */
function palette(frames) {
  const px = []; for (const f of frames.slice(0, 4)) for (let i = 0; i < f.length; i += 4) if (f[i + 3]) px.push([f[i], f[i + 1], f[i + 2]]);
  let boxes = [px];
  while (boxes.length < COLORS) {
    let best = null; boxes.forEach((b, n) => { if (b.length > 1) for (let c = 0; c < 3; c++) { let lo = 255, hi = 0; for (const p of b) { if (p[c] < lo) lo = p[c]; if (p[c] > hi) hi = p[c]; } const s = (hi - lo) * Math.sqrt(b.length); if (!best || s > best.s) best = { s, n, c }; } });
    if (!best) break; const b = boxes[best.n].sort((p, q) => p[best.c] - q[best.c]), m = b.length >> 1; boxes.splice(best.n, 1, b.slice(0, m), b.slice(m));
  }
  return boxes.map((b) => [0, 1, 2].map((c) => Math.round(b.reduce((s, p) => s + p[c], 0) / b.length)));
}
/** LZ: [count of plain bytes, bytes, length of a copy, distance], lengths of 255 go on in the next byte. */
function pack(b) {
  const out = [], last = new Map(), size = (n) => { while (n >= 255) { out.push(255); n -= 255; } out.push(n); }; let i = 0, plain = 0;
  while (i < b.length) {
    let len = 0, dist = 0; const key = i + 4 <= b.length ? b.readUInt32LE(i) : -1;
    for (const j of [last.get(key), i - box]) if (j !== undefined && j >= 0 && i - j < 65536) { let n = 0; while (i + n < b.length && b[j + n] === b[i + n]) n++; if (n > len) [len, dist] = [n, i - j]; }
    if (len < 5) { last.set(key, i++); continue; }
    size(i - plain); for (; plain < i; plain++) out.push(b[plain]); size(len); out.push(dist & 255, dist >> 8);
    for (let n = 0; n < len; n++, i++) if (i + 4 <= b.length) last.set(b.readUInt32LE(i), i); plain = i;
  }
  size(i - plain); for (; plain < i; plain++) out.push(b[plain]); size(0); out.push(0, 0);
  return Buffer.from(out);
}
let box = W * H; const parts = [], sheet = { w: (W + 4) * 10, h: (H + 4) * 8, d: Buffer.alloc((W + 4) * 10 * (H + 4) * 8 * 4) }; for (let i = 0; i < sheet.d.length; i += 4) sheet.d.set([110, 130, 150, 255], i);
Object.entries(poses).forEach(([name, frames], row) => {
  const pal = palette(frames), memo = new Map(), near = (r, g, b) => { const k = r << 16 | g << 8 | b; let v = memo.get(k); if (v === undefined) { let d = 1e9; pal.forEach((p, i) => { const e = (p[0] - r) ** 2 + (p[1] - g) ** 2 + (p[2] - b) ** 2; if (e < d) [d, v] = [e, i + 1]; }); memo.set(k, v); } return v; };
  const all = Buffer.concat(frames.map((f) => { const o = Buffer.alloc(W * H); for (let i = 0; i < W * H; i++) if (f[i * 4 + 3]) o[i] = near(f[i * 4], f[i * 4 + 1], f[i * 4 + 2]); return o; })), packed = pack(all), head = Buffer.alloc(6);
  head[0] = frames.length; head[1] = pal.length; head.writeUInt32LE(packed.length, 2); parts.push(head, Buffer.from(pal.flat()), packed);
  console.log(name, frames.length, 'frames', packed.length, 'bytes');
  for (let n = 0; n < 10; n++) { const f = Math.floor(n * frames.length / 10); for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) { const c = all[f * W * H + y * W + x]; if (c) sheet.d.set([...pal[c - 1], 255], ((row * (H + 4) + y) * sheet.w + n * (W + 4) + x) * 4); } }
});
fs.writeFileSync('assets/cat.bin', Buffer.concat(parts)); if (process.argv[2]) write(process.argv[2], sheet);
