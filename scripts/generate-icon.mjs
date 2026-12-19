import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const SIZE = 1024;
const outDir = path.resolve("src-tauri/icons");
const outPath = path.join(outDir, "app-icon.png");
fs.mkdirSync(outDir, { recursive: true });

// CRC32 table for PNG chunks
const crcTable = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) {
    c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  crcTable[i] = c >>> 0;
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function makeChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function roundedRectSdf(x, y, cx, cy, hw, hh, r) {
  const dx = Math.abs(x - cx) - hw + r;
  const dy = Math.abs(y - cy) - hh + r;
  const ox = Math.max(dx, 0);
  const oy = Math.max(dy, 0);
  return Math.hypot(ox, oy) + Math.min(Math.max(dx, dy), 0) - r;
}

function distToSegment(px, py, ax, ay, bx, by) {
  const abx = bx - ax;
  const aby = by - ay;
  const len2 = abx * abx + aby * aby;
  if (len2 === 0) return Math.hypot(px - ax, py - ay);
  const t = Math.max(0, Math.min(1, ((px - ax) * abx + (py - ay) * aby) / len2));
  return Math.hypot(px - (ax + t * abx), py - (ay + t * aby));
}

function pointInTriangle(px, py, ax, ay, bx, by, cx, cy) {
  const s1 = (px - bx) * (ay - by) - (ax - bx) * (py - by);
  const s2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy);
  const s3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay);
  const hasNeg = s1 < 0 || s2 < 0 || s3 < 0;
  const hasPos = s1 > 0 || s2 > 0 || s3 > 0;
  return !(hasNeg && hasPos);
}

function triEdgeSdf(px, py, ax, ay, bx, by, cx, cy) {
  const d = Math.min(
    distToSegment(px, py, ax, ay, bx, by),
    distToSegment(px, py, bx, by, cx, cy),
    distToSegment(px, py, cx, cy, ax, ay),
  );
  return pointInTriangle(px, py, ax, ay, bx, by, cx, cy) ? -d : d;
}

function clamp(v, lo = 0, hi = 1) {
  return Math.max(lo, Math.min(hi, v));
}

function mix(a, b, t) {
  return a + (b - a) * t;
}

function smoothstep(edge0, edge1, x) {
  const t = clamp((x - edge0) / (edge1 - edge0));
  return t * t * (3 - 2 * t);
}

const raw = Buffer.alloc(SIZE * (1 + SIZE * 4));

for (let y = 0; y < SIZE; y++) {
  const rowStart = y * (1 + SIZE * 4);
  raw[rowStart] = 0; // filter type None

  for (let x = 0; x < SIZE; x++) {
    const px = x + 0.5;
    const py = y + 0.5;

    // Outer rounded square badge
    const badgeDist = roundedRectSdf(px, py, 512, 512, 448, 448, 210);
    const badgeAlpha = 1 - smoothstep(-1.5, 1.5, badgeDist);

    let r = 0;
    let g = 0;
    let b = 0;
    let a = badgeAlpha;

    if (badgeAlpha > 0.001) {
      // Deep indigo -> electric violet -> subtle cyan highlight gradient
      const u = clamp(px / SIZE);
      const v = clamp(py / SIZE);
      const t = clamp(u * 0.55 + v * 0.55);

      r = mix(37, 109, t);
      g = mix(42, 40, t);
      b = mix(145, 217, t);

      // Soft top-left radial glow
      const glowDist = Math.hypot((px - 280) / 560, (py - 220) / 520);
      const glow = Math.pow(clamp(1 - glowDist), 2.2) * 0.34;
      r = mix(r, 99, glow);
      g = mix(g, 179, glow);
      b = mix(b, 255, glow);

      // Subtle bottom-right depth shade
      const shadeDist = Math.hypot((px - 800) / 600, (py - 840) / 600);
      const shade = Math.pow(clamp(1 - shadeDist), 2.0) * 0.25;
      r *= 1 - shade;
      g *= 1 - shade;
      b *= 1 - shade * 0.7;

      // Subtle inner rim highlight
      const rim = Math.exp(-Math.pow((badgeDist + 8) / 7, 2)) * 0.18;
      r = mix(r, 255, rim);
      g = mix(g, 255, rim);
      b = mix(b, 255, rim);

      // Minimalist white folded paper-plane glyph pointing upper-right
      // Upper wing triangle
      const w1 = triEdgeSdf(px, py, 232, 512, 796, 258, 520, 560);
      // Lower wing triangle (slightly dimmer for crisp fold contrast)
      const w2 = triEdgeSdf(px, py, 520, 560, 796, 258, 616, 780);
      // Tail fold crease triangle
      const crease = triEdgeSdf(px, py, 444, 536, 796, 258, 502, 706);

      // Soft drop shadow beneath paper plane
      const sw1 = triEdgeSdf(px, py - 24, 232, 512, 796, 258, 520, 560);
      const sw2 = triEdgeSdf(px, py - 24, 520, 560, 796, 258, 616, 780);
      const shadowAlpha = (1 - smoothstep(-10, 32, Math.min(sw1, sw2))) * 0.28;
      r *= 1 - shadowAlpha;
      g *= 1 - shadowAlpha;
      b *= 1 - shadowAlpha;

      // Paint upper wing
      const a1 = 1 - smoothstep(-1.5, 1.5, w1);
      if (a1 > 0) {
        r = mix(r, 255, a1);
        g = mix(g, 255, a1);
        b = mix(b, 255, a1);
      }

      // Paint lower wing
      const a2 = 1 - smoothstep(-1.5, 1.5, w2);
      if (a2 > 0) {
        r = mix(r, 236, a2);
        g = mix(g, 240, a2);
        b = mix(b, 255, a2);
      }

      // Paint folded center shadow wedge
      const ac = 1 - smoothstep(-1.5, 1.5, crease);
      if (ac > 0) {
        r = mix(r, 186, ac * 0.88);
        g = mix(g, 198, ac * 0.88);
        b = mix(b, 248, ac * 0.88);
      }
    }

    const idx = rowStart + 1 + x * 4;
    raw[idx] = Math.round(clamp(r / 255) * 255);
    raw[idx + 1] = Math.round(clamp(g / 255) * 255);
    raw[idx + 2] = Math.round(clamp(b / 255) * 255);
    raw[idx + 3] = Math.round(clamp(a) * 255);
  }
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0);
ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA
ihdr[10] = 0; // compression
ihdr[11] = 0; // filter
ihdr[12] = 0; // interlace

const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
const idat = zlib.deflateSync(raw, { level: 9 });
const png = Buffer.concat([
  signature,
  makeChunk("IHDR", ihdr),
  makeChunk("IDAT", idat),
  makeChunk("IEND", Buffer.alloc(0)),
]);

fs.writeFileSync(outPath, png);
console.log(`Generated ${outPath} (${png.length} bytes)`);
