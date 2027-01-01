// Copyright (c) 2026 haruka_apps. MIT License.
// node tests/web.mjs [pictures.md5]: plays DEEPER in web/pc98.wasm without a browser.
// With a list of MD5 sums of PPM files named by frame, the pictures have to be the same.
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

const { instance } = await WebAssembly.instantiate(readFileSync(new URL("../web/pc98.wasm", import.meta.url)), {});
const pc = instance.exports;
const image = readFileSync(new URL("../games/deeper/DEEPER98.IMG", import.meta.url));
/* A call may move the memory: take the address first, then the buffer. */
const bytes = (at, length, Type = Uint8Array) => new Type(pc.memory.buffer, at, length);
bytes(pc.disk(image.length), image.length).set(image);
if (!pc.start()) throw new Error("the disk does not start");

const want = new Map((process.argv[2] ? readFileSync(process.argv[2], "utf8") : "").split("\n").filter(Boolean)
  .map((line) => [Number(line.slice(-9, -4)), line.slice(0, 32)]));
const [UP, LEFT, RIGHT, DOWN, Z] = [0x3A, 0x3B, 0x3C, 0x3D, 0x29];
const turn = [LEFT, UP, RIGHT, DOWN];
const frames = 7100;
let samples = 0, loud = 0, same = 0, other = 0, seen = 0;
const from = performance.now();
for (let f = 0; f < frames; f++) {
  if (f === 250) { pc.key(Z, 1); pc.key(Z, 0); }
  if (f === 330) pc.key(Z, 1);
  if (f >= 330 && f % 40 === 0) pc.key(turn[(f / 40) % 4], 1);
  if (f >= 330 && f % 40 === 30) pc.key(turn[Math.floor(f / 40) % 4], 0);
  const n = pc.run(1);
  samples += n / 2;
  for (const v of bytes(pc.sound(), n, Int16Array)) loud = Math.max(loud, Math.abs(v));
  if (pc.pictures() !== seen || want.has(f)) {
    seen = pc.pictures();
    if (want.has(f)) {
      const rgba = bytes(pc.picture(), 640 * 400 * 4), rgb = Buffer.alloc(640 * 400 * 3);
      for (let i = 0, j = 0; i < rgba.length; i += 4) { rgb[j++] = rgba[i]; rgb[j++] = rgba[i + 1]; rgb[j++] = rgba[i + 2]; }
      const md5 = createHash("md5").update("P6 640 400 255\n").update(rgb).digest("hex");
      if (md5 === want.get(f)) same++; else other++;
    }
  }
}
const s = (performance.now() - from) / 1000;
console.log(`${frames} frames in ${s.toFixed(1)} s, ${(frames / 56.4 / s).toFixed(0)} times as fast as a PC-98; ${seen} pictures, ${samples} samples, loudest ${loud}`);
if (want.size) console.log(`${same} of ${want.size} pictures are the same`);
if (other || !loud || seen < 1000) process.exit(1);
