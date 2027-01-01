"""The music: original tunes for the three square waves of the YM2203. Copyright (c) 2027 haruka_apps. MIT License.

A line of music is a list of note:length (16ths). @x changes the instrument. R is a rest.
Out: per song: pictures per 16th, then three lines of bytes: 0-127 note, 128 rest, each with a length in
16ths; 129 + instrument; 255 from the start again; 254 the end."""
import sys

OUT = sys.argv[1]
N = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}
# name: volumes (one per picture, the last one stays), steps added to the note in turn, trembling, falling
INS = {
    "lead": ([15, 15, 14, 14, 13, 13, 13, 12, 12, 12, 11, 11, 11, 10], [0], 2, 0),
    "soft": ([6, 8, 10, 11, 11, 11, 10, 10, 10, 9], [0], 2, 0),
    "echo": ([8, 8, 7, 7, 6, 6, 5, 5, 4], [0], 1, 0),
    "pluck": ([13, 11, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0], [0], 0, 0),
    "bass": ([15, 15, 14, 13, 12, 12, 11, 10, 9], [0], 0, 0),
    "min": ([10, 10, 9, 9, 8, 8, 7, 7, 6], [0, 3, 7], 0, 0),
    "maj": ([10, 10, 9, 9, 8, 8, 7, 7, 6], [0, 4, 7], 0, 0),
    "sus": ([10, 10, 9, 9, 8, 8, 7, 7, 6], [0, 5, 7], 0, 0),
    "dim": ([10, 10, 9, 9, 8, 8, 7, 7, 6], [0, 3, 6], 0, 0),
    "oct": ([12, 12, 10, 9, 8, 7, 6, 5, 4, 3], [0, 12], 0, 0),
    "kick": ([15, 15, 13, 10, 6, 0], [0], 0, 9),
    "snare": ([13, 11, 9, 7, 5, 3, 0], [0, 7, -5, 11, 2, -8], 0, 2),
    "hat": ([6, 3, 0], [0, 5], 0, 0),
}
NAMES = list(INS)


def midi(t):
    n, i = N[t[0]], 1
    while t[i] in "#b":
        n += 1 if t[i] == "#" else -1
        i += 1
    return n + 12 * (int(t[i:]) + 1)


def line(text):
    out, n = [], 0
    for t in text.replace("|", " ").split():
        if t[0] == "@":
            out.append(129 + NAMES.index(t[1:]))
            continue
        a, l = t.split(":")
        out += [128 if a == "R" else midi(a), int(l)]
        n += int(l)
    return out, n


def chords(prog, per, pattern="2 2 2 2 2 2 2 2"):
    """prog: 'A3min F3maj': struck with this rhythm, each for per 16ths."""
    s = ""
    for c in prog.split():
        root = c[:-3]
        s += f"@{c[-3:]} " + " ".join((f"R:{p[1:]}" if p[0] == "-" else f"{root}:{p}") for p in pattern.split()) + " "
    return s


def drums_bass(prog, style):
    """The lowest voice: bass notes with a drum now and then, one bar of 16 for each root."""
    s = ""
    for r in prog.split():
        up = r[:-1] + str(int(r[-1]) + 1)
        s += {
            "drive": f"@kick C3:1 @bass {r}:1 {r}:1 {up}:1 @snare C6:1 @bass {r}:1 {up}:2 @kick C3:1 @bass {r}:1 {r}:1 {up}:1 @snare C6:1 @bass {r}:1 {up}:1 {r}:1 ",
            "run": f"@kick C3:1 @bass {r}:1 {up}:1 {r}:1 @snare C6:1 @bass {up}:1 @kick C3:1 @bass {up}:1 @kick C3:1 @bass {r}:1 {up}:1 {r}:1 @snare C6:1 @bass {up}:1 {r}:1 {up}:1 ",
            "heavy": f"@kick C3:1 @bass {r}:3 @snare C6:1 @bass {r}:1 {r}:2 @kick C3:1 @bass {r}:1 @kick C3:1 @bass {r}:1 @snare C6:1 @bass {r}:3 ",
            "slow": f"@bass {r}:8 {up}:4 {r}:4 ",
            "pulse": f"@kick C3:1 @bass {r}:5 {r}:2 @kick C3:1 @bass {r}:3 {up}:2 {r}:2 ",
        }[style]
    return s


SONGS = {
    "TITLE": (9, [
        "@soft E5:6 D5:2 C5:4 B4:4 | A4:12 C5:4 | G5:6 E5:2 D5:4 C5:4 | B4:12 R:4 | A5:6 G5:2 E5:4 D5:4 | C5:8 A4:4 C5:4 | F5:6 E5:2 D5:4 C5:4 | D5:8 E5:8",
        chords("A3min F3maj C4maj G3maj A3min F3maj D4min E3sus", 16, "2 2 2 2 2 2 2 2"),
        drums_bass("A2 F2 C2 G2 A2 F2 D2 E2", "slow")]),
    "RING": (6, [
        "@lead D5:6 A4:2 D5:2 E5:2 F5:4 | D5:6 Bb4:2 D5:2 F5:2 A5:4 | G5:6 E5:2 C5:2 E5:2 G5:4 | E5:8 C#5:4 A4:4 |"
        " D5:6 A4:2 D5:2 E5:2 F5:4 | G5:4 F5:4 D5:4 Bb4:4 | Bb4:2 D5:2 G5:4 F5:2 E5:2 D5:4 | C#5:8 E5:4 A5:4 |"
        " A5:4 F5:2 D5:2 A5:4 C6:4 | Bb5:4 F5:2 D5:2 Bb5:4 A5:4 | G5:4 E5:2 C5:2 G5:4 Bb5:4 | A5:12 R:4 |"
        " F5:4 D5:2 A4:2 F5:2 G5:2 A5:4 | Bb5:6 A5:2 G5:4 F5:4 | E5:4 F5:4 G5:4 E5:4 | D5:14 R:2",
        chords("D4min Bb3maj C4maj A3maj D4min Bb3maj G3min A3maj D4min Bb3maj C4maj A3maj D4min Bb3maj A3maj D4min", 16, "-2 2 2 2 -2 2 2 2"),
        drums_bass("D2 Bb1 C2 A1 D2 Bb1 G1 A1 D2 Bb1 C2 A1 D2 Bb1 A1 D2", "drive")]),
    "JET": (5, [
        "@lead E5:4 G5:4 B5:6 A5:2 | G5:8 E5:8 | F#5:4 A5:4 D6:6 C6:2 | B5:12 R:4 | E5:4 G5:4 B5:4 E6:4 | D6:4 B5:4 G5:8 | A5:4 G5:4 F#5:4 D5:4 | E5:14 R:2 |"
        "@pluck E6:2 B5:2 G5:2 E5:2 E6:2 B5:2 G5:2 B5:2 | C6:2 G5:2 E5:2 C5:2 C6:2 G5:2 E5:2 G5:2 | D6:2 A5:2 F#5:2 D5:2 D6:2 A5:2 F#5:2 A5:2 | B5:2 F#5:2 D5:2 B4:2 B5:2 F#5:2 D5:2 F#5:2",
        chords("E4min C4maj D4maj B3min E4min G3maj D4maj E4min E4min C4maj D4maj B3min", 16, "1 1 2 1 1 2 1 1 2 1 1 2"),
        drums_bass("E2 C2 D2 B1 E2 G1 D2 E2 E2 C2 D2 B1", "run")]),
    "STAR": (6, [
        "@lead C5:3 R:1 C5:2 Eb5:2 F#5:4 G5:4 | C5:3 R:1 C5:2 Eb5:2 Bb5:4 Ab5:4 | G5:6 F#5:2 G5:2 Ab5:2 F5:4 | D5:8 B4:8 |"
        " C5:3 R:1 C5:2 Eb5:2 F#5:4 G5:4 | C6:6 B5:2 Ab5:4 G5:4 | F5:4 Ab5:4 D5:4 F5:4 | G5:8 B5:8",
        chords("C4min C4min Ab3maj G3maj C4min Ab3maj F3min G3maj", 16, "1 -1 1 1 -2 2 1 -1 1 1 -2 2"),
        drums_bass("C2 C2 Ab1 G1 C2 Ab1 F1 G1", "heavy")]),
    "FALL": (7, [
        "@soft C#6:8 A5:8 | C6:8 A5:8 | B5:8 G5:8 | A#5:8 F#5:8 | C#6:4 A5:4 F#5:8 | C6:4 A5:4 F5:8 | B5:4 G5:4 E5:8 | A#5:4 G5:4 D#5:8",
        chords("F#3min F3maj E3min D#3dim F#3min F3maj E3min D#3dim", 16, "1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1"),
        drums_bass("F#2 F2 E2 D#2 F#2 F2 E2 D#2", "pulse")]),
    # The last one: the second voice plays what the first played half a bar before. The past comes back.
    "LIGHT": (5, [
        "@lead D5:4 F5:4 A5:4 C6:4 | A5:4 G5:4 F5:4 A5:4 | D6:4 C6:4 A5:4 G5:4 | F5:4 G5:4 A5:8 | D5:4 A5:4 F5:4 C6:4 | D6:8 A5:4 C6:4 | F6:4 D6:4 C6:4 A5:4 | G5:4 A5:4 D5:8",
        "@echo D5:4 R:4 | D5:4 F5:4 A5:4 C6:4 | A5:4 G5:4 F5:4 A5:4 | D6:4 C6:4 A5:4 G5:4 | F5:4 G5:4 A5:8 | D5:4 A5:4 F5:4 C6:4 | D6:8 A5:4 C6:4 | F6:4 D6:4 C6:4 A5:4 | G5:4 A5:4",
        drums_bass("D2 F1 Bb1 D2 D2 Bb1 F1 G1", "run")]),
    "END": (8, [
        "@soft D5:6 A4:2 D5:2 E5:2 F#5:4 | D5:6 B4:2 D5:2 F#5:2 A5:4 | G5:6 E5:2 C#5:2 E5:2 G5:4 | F#5:8 D5:8 | B5:6 A5:2 F#5:4 D5:4 | G5:4 F#5:4 E5:4 D5:4 | E5:4 F#5:4 G5:4 C#5:4 | D5:16",
        chords("D4maj B3min A3maj D4maj B3min G3maj A3maj D4maj", 16, "4 4 4 4"),
        drums_bass("D2 B1 A1 D2 B1 G1 A1 D2", "slow")]),
    "OVER": (8, ["@soft D5:4 C5:4 Bb4:4 A4:4 | F4:8 D4:8 !", "@min D4:8 Bb3:8 | D3:16 !", "@bass D2:8 Bb1:8 | D2:16 !"]),
}
with open(OUT + "/music.h", "w") as f:
    f.write("/* Made by tools/mkmusic.py. Copyright (c) 2027 haruka_apps. MIT License. */\n")
    f.write("static const struct instrument { const u8 *volume; const s8 *steps; u8 volumes, many, trembles, falls; } instruments[] = {\n")
    for k, (v, s, t, d) in INS.items():
        f.write(f"    {{(const u8[]){{{','.join(map(str, v))}}}, (const s8[]){{{','.join(map(str, s))}}}, {len(v)}, {len(s)}, {t}, {d}}}, /* {k} */\n")
    f.write("};\n")
    for k, (tempo, ls) in SONGS.items():
        lens = []
        for i, l in enumerate(ls):
            end = "!" in l
            b, n = line(l.replace("!", ""))
            lens.append(n)
            f.write(f"static const u8 song_{k}_{i}[] = {{{','.join(map(str, b + [254 if end else 255]))}}};\n")
        assert len(set(lens)) == 1, (k, lens)
        print(k, lens[0] // 16, "bars", round(lens[0] * tempo / 56.4, 1), "s")
    f.write("static const struct song { u8 tempo; const u8 *line[3]; } songs[] = {\n")
    for k, (tempo, ls) in SONGS.items():
        f.write(f"    {{{tempo}, {{song_{k}_0, song_{k}_1, song_{k}_2}}}},\n")
    f.write("};\n")
with open(OUT + "/songs.h", "w") as f:
    f.write("enum { SONG_NONE, " + ", ".join("SONG_" + k for k in SONGS) + " };\n")
