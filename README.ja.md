# esp32-pc98（非公式）

**マイコンの中の PC-98。NEC の 386 パソコンのエミュレーターを Rust で書いて、ESP32-S3 で動かしています。Linux 7.2 が起動し、自作の 3D シューティング 2 本が、256 色・音つきで遊べます。『奥へ、もっと奥へ（DEEPER）』と、ブラックホールのまわりを飛ぶ『光が曲がる宇宙（BENT LIGHT）』です。** （[English](README.md)）

先輩の [98S3](https://github.com/mochimochi-man/98S3)（ESP32-S3 の PC-9801）との違いは、386 の 32 ビットのモードまでまねるので PC-98 用の Linux が起動することと、同じ物がブラウザーでも動くことです。

### ▶ ブラウザーで遊ぶ：[奥へ、もっと奥へ](https://harukaappscreate.github.io/esp32-pc98/)／[光が曲がる宇宙](https://harukaappscreate.github.io/esp32-pc98/#bentlight)

[<img src="images/deeper.gif" width="49%" alt="エミュレーターで動く DEEPER。巨大戦艦、夜の都市、トンネル、液体金属、フラクタル">](https://harukaappscreate.github.io/esp32-pc98/) [<img src="images/bentlight.gif" width="49%" alt="エミュレーターで動く BENT LIGHT。ブラックホールと曲がった輪、ねじれた光の柱、裂ける星、落下、光の輪">](https://harukaappscreate.github.io/esp32-pc98/#bentlight)

このページでは、同じエミュレーターを WebAssembly にして、あなたのパソコンやスマホの中で動かしています。下の説明は、基板で動かす話です。

JIT なし、エミュレーターの中にアセンブリもなし。Rust（`no_std`）だけで書いた、すなおなインタープリターです。NEC の ROM は要りません。入ってもいません。

> 個人が趣味で作った**非公式**のものです。NEC や、ここに出てくるソフトの作者とは関係ありません。無保証です。

## 何が動くか

| | | 実機で確認 |
|---|---|---|
| **DEEPER** | 上の左の 3D シューティング。題名と 7 つの場面。MIT、[同梱](games/deeper/) | ○ |
| **BENT LIGHT**（光が曲がる宇宙） | 上の右の 3D シューティング。題名と 5 つの面と、終わりの画面。MIT、[同梱](games/bentlight/) | ○ |
| **Linux 7.2** | awemorris さんの [Linux/pc98](https://github.com/awemorris/linux-pc98)（BusyBox）。メモリー 5 MB で、コマンドが打てる所まで | ○ |
| **256 色のデモ** | ファームウェアに内蔵。ディスクが無いときに始まる | パソコン版でだけ確認 |
| **FreeDOS(98)** | [PC-98 用の FreeDOS](https://github.com/lpproj/fdkernel)。`A:\>` が出て `DIR` が動く所まで | パソコン版でだけ確認 |

Linux と FreeDOS は、このリポジトリには入っていません。[小さなプログラム](tools/make_disks.py)が、作者の配っている所から取ってきます。

![エミュレーターの PC-98 で Linux 7.2 が起動し、uname、cpuinfo、free に答える](images/linux.gif)

![DEEPER の 6 つの場面](images/scenes.png)

![BENT LIGHT の題名と 5 つの面](images/bentlight_scenes.png)

BENT LIGHT でブラックホールの上に見えるアーチは、まわりの平らな円盤の、向こう側です。光が曲がって、上を越えて届きます。穴の向こうの敵は 2 つに見え、弾も曲がります。光の道は、今のパソコンで前もって計算しました。386 がその場でするのは、色を動かすことと、敵・弾・自機を描くことです。[くわしい説明](games/bentlight/README.ja.md)

画像は、同じエミュレーターをパソコンで動かして撮りました（基板と同じ 8 MHz の設定）。Linux の GIF は、起動の部分だけ 4 倍速です。ゲームは、それぞれ 1 回のプレイから何か所かをつないでいます（BENT LIGHT は、デモから）。

## 速さ

2027 年 1 月 1 日の、基板のログの数字です（ESP32-S3 240 MHz、PSRAM 40 MHz）。

| | PC-98 の速さ | CPU 役のコアが働いた時間 | 液晶に出た新しい絵 |
|---|---|---|---|
| **DEEPER**、160 秒（デモ 1 周の全場面と題名） | **1 秒 55.1〜56.4 コマ**（56.4 が全速） | 61〜84% | 1 秒 8.3〜14.3 枚、平均 11 枚 |
| DEEPER、液体金属の場面（いちばん重い） | 56.4 | 84% | 1 秒 8.3〜8.6 枚 |
| **Linux**、入力待ち | **56.4** | 16% | 1 秒 3〜4 枚 |
| Linux、起動中 | カーネルを読む 12 秒は 9、そのあと 33〜45 | 84〜99% | 1 秒 3〜4 枚 |

Linux は、ログの最初の行から *Please press Enter* まで約 42 秒です。

BENT LIGHT は、基板で遊びましたが、数字は測っていません。同じ 8 MHz の設定のパソコン版では、新しい絵は 1 秒に 10〜25 枚です。

「fps」は 2 種類あります。左の数字は、PC-98 が時間どおりに動いているか。曲、時計、ゲームの進む速さはこれで決まります。右の数字は、目に見える絵が 1 秒に何枚変わるか。DEEPER は全部の点を 386 が計算して描くので、1 枚に 4〜7 コマかかります。ゲームの右下に出る数字は、右の方です。

### なぜ 56.4 なのか

PC-98 がモニターに画面を送る回数は、1 秒に 60 回ではなく 56.4 回です。点を送る速さから決まります。

```
21.0526 MHz ÷（横 848 点 × 縦 440 本）＝ 56.4 Hz      （1 本は 24.83 kHz）
```

848 と 440 には、640×400 の外側の、見えない部分も入っています。モニターの仕様書にも載っています。例：[24.83 kHz・56.42 Hz、848×440](https://auto.manualsonline.com/manuals/mfg/acer/acer_al1715_etl2102105.html?p=13)、[24.8 kHz・56.4 Hz、21.053 MHz](https://jp.sharp/products/llt1820/text/system.html)。

このエミュレーターは、1 コマごとに 386 のクロック 140,000 回分を進めます。140,000 × 56.4 ＝ 1 秒に約 790 万回、つまり PC-98 の「8 MHz」です。56.4 に届いたら、次のコマまで待ちます。これより速いと、本物より速い PC-98 になってしまいます。命令ごとのクロック数は簡単にしてあるので、プログラムの速さを測る用途には向きません。

## 用意するもの

- **ESP32-S3 N16R8** の基板（フラッシュ 16 MB、PSRAM 8 MB）。ピンが付いているもの
- 2.4 インチの SPI 液晶、240×320、**ILI9341**
- ジャンパー線 8 本と、データが通る USB ケーブル
- Chrome か Edge が入ったパソコン

| 液晶 | 基板 | |
|---|---|---|
| VCC | 5V | 下の注意を読んでください |
| GND | GND | |
| CS | 3 | |
| RESET | 1 | |
| DC | 2 | |
| SDI（MOSI） | 42 | |
| SCK | 41 | |
| LED | 3V3 | 画面の明かり |

液晶のほかの端子はつなぎません。[esp32-x68k](https://github.com/harukaappscreate/esp32-x68k) と同じ配線なので、1 枚の基板で両方遊べます。

- **線をつなぐ・外すときは、USB ケーブルを抜いてから。**
- **「3」と「3V3」を取り違えないでください。**
- 5V につなぐのは VCC だけです。それも、液晶の説明書で 5V でよいと確かめてからにしてください（3.3V 専用のものもあります）。番号の端子に 5V をつなぐと、基板が壊れることがあります。
- USB の差し込み口が 2 つあるときは、「USB」か「USB-OTG」の方です。「UART」「COM」ではありません。

画面はブラウザーにも出るので、液晶なしでも動くかもしれません（試していません）。

## 基板に書き込む

**基板に今入っているものは消えます。**

### ゲームを 1 本：Chrome だけでできる方法

1. [`esp32-pc98-deeper.bin`](https://github.com/harukaappscreate/esp32-pc98/releases/latest/download/esp32-pc98-deeper.bin)（3.8 MB）か [`esp32-pc98-bentlight.bin`](https://github.com/harukaappscreate/esp32-pc98/releases/latest/download/esp32-pc98-bentlight.bin)（9.7 MB）をダウンロードします。基板に入るのは、どちらか 1 本です。
2. <https://espressif.github.io/esptool-js/> を Chrome で開きます（チップの会社の書き込みツール）。**Connect** を押して、「USB JTAG/serial debug unit」を選びます。
3. *Flash Address* を **`0x0`** に書きかえ、ファイルを選んで、**Program** を押します。ほかの欄はそのままです。DEEPER は 10 秒で終わりました。BENT LIGHT は、その 2 倍半の大きさです。
4. 終わったら USB ケーブルを抜いて、また挿します。書き込みのページは閉じます。

Connect で見つからないとき：**BOOT** を押したまま **RST** を押して離し、BOOT を離してから、もう一度。

### Linux も入れる：ソースから作る方法

[Rust](https://rustup.rs/) と Python 3 が要ります。

```sh
cargo install espup espflash --locked
espup install                     # このチップ用の Rust。最初の 1 回だけ
. ~/export-esp.sh                 # ターミナルを開くたびに（macOS、Linux）

cd firmware/esp32s3 && cargo build --release && cd ../..
python3 tools/make_disks.py       # Linux と FreeDOS を取ってきて build/pc98_fs.img を作る

espflash flash --confirm-port --flash-size 16mb --partition-table firmware/esp32s3/partitions.csv \
    firmware/esp32s3/target/xtensa-esp32s3-none-elf/release/pc98-esp32s3
espflash write-bin --confirm-port 0x310000 build/pc98_fs.img
```

液晶が青くなり、左上に緑の四角が並んでから、Linux が始まります。Linux を入れていないときは、すぐ DEEPER が始まります。BENT LIGHT を入れるときは、`make_disks.py` の行を `python3 tools/make_disks.py --bentlight` にします。

## 使い方

![基板を操作するページ](images/page.png)

1. [基板の操作ページ](https://harukaappscreate.github.io/esp32-pc98/web/pad.html)を Chrome か Edge で開きます（このリポジトリの `web/pad.html` です。ダウンロードして直接開いても使えます）。
2. 右上の「基板とつなぐ」を押して、*esp32-pc98* を選びます。
3. 「画面を映す」を押すと、画面と音が出ます。

| ボタン | |
|---|---|
| 高画質で写真に保存 / 録画を始める | 640×400 の画像 / 音つきの動画 |
| Linux 7.2 を起動 / DEEPERを起動 / フロッピーを起動 / 256色デモを起動 | 起動するものを選ぶ（フロッピーは FreeDOS） |
| ピポッ！を見る | PC-98 がメモリーを数える画面 |
| 早送り (ふつう/最高速) | 56.4 で止めずに走らせる |
| CPU を速くする (8MHz/おまかせ) | 余った時間で 386 を速くする。Linux 向き。DEEPER ではあまり変わりません |
| 状態を表示 / リセット / 書き込みモード | 数字を出す / リセット / 書き込みの準備 |

| | |
|---|---|
| DEEPER | 矢印キーか W A S D：動く。Z、X、スペース：撃つ、始める。F：右下の数字。パソコンにつないだゲームパッドでも |
| BENT LIGHT | 同じキー。題名で 20 秒待つと、デモが最後まで遊びます。やられたら、9 秒以内に Z で、その場で続きから。得点の下 1 けたが、続けた回数です |
| Linux | 最初に Enter を 1 回。そのあと `uname -a`、`free`、`cat /proc/cpuinfo` など |

BENT LIGHT を書き込んだ基板では、「Linux 7.2 を起動」のボタンで BENT LIGHT が始まります。

基板は USB の音の装置にもなります（*esp32-pc98 Audio*）。

## 動かないもの・足りないもの

- 上の表のソフトのために作りました。ほかの PC-98 のソフト、MS-DOS、Windows は試していません。仮想 8086 モードと、小数の計算装置（FPU）はありません
- 音は、ビープ音と、YM2203 の四角い波の 3 音です。FM 音源の音は鳴りません
- 漢字は、ほとんどが四角になります。少ししか入れていないためです
- EGC、マウス、通信
- Linux がディスクに書いたものは、次の起動で消えます
- 液晶の点の数は PC-98 の 4 分の 1 です。細かい文字は、ブラウザーの方が読みやすいです

## しくみ

| 部分 | 役目 |
|---|---|
| [`crates/i386`](crates/i386) | 386。リアルモード、プロテクトモード、ページング、タスク。`src/fast.rs` は、よくある 32 ビットの命令のための近道です。近道とふつうの道が同じ答えになるかを、テストが比べます |
| [`crates/pc98-core`](crates/pc98-core) | PC-98 本体。メモリー、割り込み、タイマー、文字、16 色と 256 色、ディスク、フロッピー、音、一から書いた BIOS |
| [`crates/pc98-flashfs`](crates/pc98-flashfs) | フラッシュの中のディスクを読む |
| [`crates/pc98-pc`](crates/pc98-pc) | 同じ PC-98 をパソコンで動かす。窓は出さず、PNG、WAV、文字に書き出す |
| [`firmware/esp32s3`](firmware/esp32s3) | 基板用。コア 1 つが 386 の役、もう 1 つが液晶、USB、音、ページの係 |
| [`games/deeper`](games/deeper) | 386 の上で直接動く、C で書いた DEEPER。ディスクは同梱。Makefile で作り直せます |
| [`games/bentlight`](games/bentlight) | 同じ作りの BENT LIGHT |
| [`web/pad.html`](web/pad.html) | 基板の操作ページ。外から何も読み込みません |
| [`crates/pc98-web`](crates/pc98-web)、[`index.html`](index.html) | ブラウザーの中の同じ PC-98。`web/pc98.wasm` はここから作ります |

基板が無くても、パソコンで試せます。

```sh
cargo run --release -p pc98-pc -- --hdd0 games/deeper/DEEPER98.IMG --ext-mb 5 --frames 600 --out deeper.png
cargo test --release
```

ブラウザー版を自分のパソコンで開くときは、`python3 -m http.server` を動かして <http://localhost:8000/> へ。プログラムを作り直すときは（最初に 1 回 `rustup target add wasm32-unknown-unknown`）：

```sh
cargo build --profile wasm --lib --target wasm32-unknown-unknown -p pc98-web
cp target/wasm32-unknown-unknown/wasm/pc98_web.wasm web/pc98.wasm
node tests/web.mjs
```

何をどう確かめたかは [CHECKED.md](CHECKED.md)（英語）にあります。

## 先にこの道を歩いた人たち

- mochimochi-man さんの [98S3](https://github.com/mochimochi-man/98S3)：ESP32-S3 の PC-9801。こちらが先です。C で、286 と、386 の命令の一部
- 同じ mochimochi-man さんの np2_espresso：さらに前（2026 年 8 月）に公開された、ESP32-S3 の PC-9801。np2kai をもとにした物です。2027 年 1 月 1 日にはページが見つからなかったので、[動かした人の記事](https://note.com/naokiya_sgc/n/n0ccd64777f16)を載せます
- Chunhui He さんの [tiny386](https://github.com/hchunhui/tiny386)：ESP32-S3 の IBM PC。Linux と Windows 95 が動きます。C
- [neetan](https://github.com/neetandev/neetan) と [pc98-rust](https://github.com/takahirox/pc98-rust)：Rust の PC-98 エミュレーター。パソコンとブラウザー用

コードはどれからも使っていません。

## AI の使い方

アイデア、何を動かすかの決定、実機での確認は haruka_apps です。どの版も実際の基板で動かし、そのログが直す手がかりになりました。「JIT なし」「Rust だけ」も haruka_apps の決定です。AI が 386 を速くするためにアセンブリを 6 か所入れたときは、外すことになりました。プログラムと測定は AI が行いました。1 つの AI が、Linux と DEEPER までの最初の版を書きました。そのあと Claude が、基板で止まる原因を見つけ、386・DEEPER・液晶を速くし、全体を点検して、このページを書きました。DEEPER とファームウェアの土台は、haruka_apps の前の作品 [esp32-x68k](https://github.com/harukaappscreate/esp32-x68k) のもので、これも AI の助けを借りて作ったものです。BENT LIGHT は Claude が作りました。「メガデモの技を使いまくった 3D ゲーム」という注文、いくつかの案からの選択、「デモをつける」「その場で続きから」という決定、実機で遊ぶことは haruka_apps です。

## ライセンス

DEEPER と BENT LIGHT も含めて [MIT](LICENSE) です。ほかの人のものは [THIRD_PARTY.md](THIRD_PARTY.md)（英語）に書いてあります。

PC-98、PC-9801、PC-9821 は NEC の製品の名前です。Linux® は、米国その他の国における Linus Torvalds の登録商標です。
