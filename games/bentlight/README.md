# BENT LIGHT（光が曲がる宇宙）

A 3D shooter around a black hole, for a PC-9821 with 256 colours and a 386 at about 8 MHz. Sound: the three square waves of the YM2203. ([日本語](README.ja.md)) **[Play it in the browser](https://harukaappscreate.github.io/esp32-pc98/#bentlight)**

| Scene | What you see | How |
|---|---|---|
| 1 The ring | A black hole and its disk. What is behind the hole appears twice, and shots fall on bent ways | 44 pictures of the disk from different heights, a table that says where the light of each point arrives, colours that go around |
| 2 The jet | A twisted beam | Lines drawn beforehand, a different one for each line of the screen |
| 3 The torn star | A star that is pulled apart | 48 pictures of balls that melt together, made beforehand. The colours and the movement of the whole are made while you play |
| 4 The fall | A tunnel out of your own trail | The last picture is copied 16/15 times as large and turned a little, and something new is drawn in the middle |
| 5 The ring of light | At this distance light can go around in a circle. The enemies are you, 1.2 to 3.4 seconds ago. A shot that misses comes around again | One picture, colours that go around, and a record of where you were |

**Keys**: arrow keys or W A S D, and Z (X, Space) to fire. After 20 seconds at the title it plays by itself to the end. When you are shot down, Z within 9 seconds goes on from the same place. The last digit of the score counts how often you did.

## What is right, and what is not

- The way of the light around a black hole that does not turn is calculated with the formula for it, `u″ = 3u² − u` with `u = 1/r`, in `tools/hole.py`. That happened beforehand, on a computer of today. No 386 of that time would have done it while you play.
- One side of the disk comes towards you and is brighter. The real difference is larger; the other side would be nearly black.
- Shots fall around the hole by the rule for that, but yours are pulled a little towards an enemy when they are near. Without that it is hard to hit on a bent way.
- In scenes 3 and 5 you cannot fly around: the star and the disk are finished pictures, seen from one side.
- Scene 4 is fantasy. Nobody would see that.

## Make it

`BENT98.IMG` is ready to use. To make it again: `make`, with clang, lld, Python 3, NumPy, Pillow and the font Noto Sans CJK (`make FONT=/where/it/is/NotoSansCJK-Black.ttc`). It appears as `build/BENT98.IMG`. Other versions of these may make other bytes.

The start, the interrupts (`boot.S`, `crt0.S`), the keys and the small letters are those of [DEEPER](../deeper), by the same author. Assembly is only there and in the instructions that copy many dots at once. The eight tunes were written for this game.

[MIT](LICENSE). The name on the title is a picture drawn with Noto Sans CJK JP (SIL Open Font License).
