# Poyo's Frame Utils

[English README (README.md)](README.md)

**Steam Frame**（`aarch64-unknown-linux-gnu`、SteamOS ARM64）向けの軽量なネイティブ Rust 製設定アプリです。スタンドアローンプレイ中と PCVR ストリーミング中のどちらでも、VR 内の OpenVR ダッシュボードオーバーレイから操作でき、OpenVR が使えない環境ではデスクトップ／Gamescope ウィンドウとして起動します。

## 主な機能

- **VR ダッシュボードオーバーレイとデスクトップフォールバック**: `egui` で描画した画面を OpenVR ダッシュボードオーバーレイ（`poyo.frameutils`）として表示し、起動時は明るさや解像度倍率・端末パフォーマンスなどの代表的な項目を集約した **トップページ（Home）** が開きます。OpenVR や OpenGL が利用できない環境では `eframe`（`glow`）の通常ウィンドウへ自動で切り替わります。
- **SteamVR 設定の管理**:
  - SteamVR ランタイムおよびドライバ（`driver_cv` や `frame_hmd/resources/frame_hmd_additional.vrsettings` 等）の既定値・上書き設定を走査して設定キーを動的に読み込み、調整済みメタデータと組み合わせて表示します。
  - OpenVR 接続中は `IVRSettings`（`Sync`）のみで反映して `steamvr.vrsettings` を直接上書きせず、未接続時は原子的書き込みと自動バックアップでファイルを更新します。
  - 設定ごとに反映タイミング（即時反映、アプリ再起動、SteamVR 再起動、端末再起動）をバッジで表示します。アプリ側から再起動を自動実行することはありません。
  - アプリ別の SteamVR 上書き設定（`steamvr.vrsettings` の `steam.app.<appid>` セクション）の編集に対応し、明示指定されたアプリ提供ファイル `vrpreferences.json` は読み取り専用で閲覧できます。
- **SteamOS / ハードウェア制御（Linux）**:
  - `steamos-manager` D-Bus（`com.steampowered.SteamOSManager1`、**セッションバス**のみ）を動的に検査し、許可リスト項目（`GpuPerformanceLevel1`、`PerformanceProfile1`、`CpuBoost1`、および Advanced モードでの `CpuScaling1` / `CpuScheduler1`）は型付き UI で操作、そのほかの項目は読み取り専用で表示します（D-Bus メソッドは一切呼び出しません）。
  - `sysfs`（`hwmon`、`power_supply`、`backlight`、`leds/*backlight*`）を読み取り専用で監視し、VR 空間の明るさ調整には `steamvr.analogGain` を案内します。
  - 端末情報（`/usr/share/deckard/version`、`mesavars.sh`、OS・カーネル情報、`DeviceModel`）の表示と、ホームパス・ユーザー名・ビルドホスト情報をマスクしたログアーカイブ（`.tar.gz`）の出力に対応します。
- **安全ガード・バックアップ・プリセット**:
  - ハード制限は解除不可、ソフト範囲外の変更はセッション限定の安全ロック解除と確認ダイアログを必須とします。メタデータ未登録キーの編集にはセッション限定の Advanced モードが必要です。
  - 視覚影響のあるライブ変更では 15 秒の確認カウントダウンを表示し、タイムアウト、ダッシュボード非表示化、アプリ終了時に元の値へ自動復帰します。
  - 変更前の自動バックアップ（初回 `original` は永続保持）と変更ジャーナルによる取り消しに対応します。
  - プリセットの保存・読み込み・失敗時ロールバック付きの一括適用に対応します。
- **テーマと多言語対応**:
  - `#dc143c` を基調とした **ダークモード**（既定）と **ライトモード** を再起動なしで切り替えられ、警告・エラー・破壊的操作を主要アクションと区別して表示します。
  - 日本語（`ja`）と英語（`en`）をライブで切り替えられ、OFL-1.1 の日本語フォント（`M PLUS 1p Regular`）を同梱しています。

## CLI オプションと動作モード

```text
poyo-frame-utils [--mode auto|overlay|desktop] [--mock] [--lang ja|en] [--theme dark|light]
                 [--openvr-lib <path>] [--vrpath <file>] [--steamvr-settings <file>]
                 [--vrpreferences <file>] [--deckard-dir <dir>] [--steam-logs <dir>]
poyo-frame-utils register-manifest [--autolaunch]
poyo-frame-utils unregister-manifest
poyo-frame-utils diagnose [--json]
```

- `--mode auto`（既定）: OpenVR オーバーレイとしての初期化を試み、失敗した場合は理由を示すバナー付きでデスクトップウィンドウを開きます。
- `--mode overlay`: オーバーレイ初期化に失敗した場合、フォールバックせず非ゼロの終了コードで終了します。
- `--mode desktop`: 最初からデスクトップ／Gamescope ウィンドウで起動します。
- `--mock`: 合成フィクスチャを使ったモックバックエンドで起動します（Windows 等での UI 確認向け）。
- `register-manifest` / `unregister-manifest`: `poyo-frame-utils.vrmanifest` を生成し、OpenVR へ登録または登録解除します。
- `diagnose [--json]`: OpenVR、Steam / SteamVR パス、スキーマ走査、マニフェスト状態、`steamos-manager`、`sysfs`、`deckard` 情報の診断結果を出力します。

### パス上書きと設定ファイル

パスの優先順位は **CLI フラグ > 環境変数 > `config.toml` の `[paths]` > 自動探索候補** です。

対応する環境変数:

- `FRAME_UTILS_OPENVR_LIB`
- `FRAME_UTILS_VRPATH`
- `FRAME_UTILS_STEAMVR_SETTINGS`
- `FRAME_UTILS_VRPREFERENCES`
- `FRAME_UTILS_DECKARD_DIR`
- `FRAME_UTILS_STEAM_LOGS`

言語（`[ui] lang`）とテーマ（`[ui] theme`）は設定ディレクトリの `config.toml`（Linux: `$XDG_CONFIG_HOME/poyo-frame-utils/config.toml`、Windows: `%APPDATA%\poyo-frame-utils\config\config.toml`）に保存されます。優先順位は言語が `--lang` > `config.toml` > OS ロケール > `en`、テーマが `--theme` > `config.toml` > `dark` です。

## OpenVR ライブラリが見つからない場合

本アプリには `libopenvr_api.so` および `openvr_api.dll` を同梱していません。Steam Frame（SteamOS ARM64）環境では OS 標準パス `/usr/lib/libopenvr_api.so`（実体 `/opt/steamvr/bin/linuxarm64/libopenvr_api.so`）が導入済みであり、そのまま読み込まれます。実行時の探索順序は次のとおりです。

1. `--openvr-lib` / `FRAME_UTILS_OPENVR_LIB` / `config.toml` の `[paths]`（`openvr_lib`）
2. `<vrpath.runtime[*]>/bin/linuxarm64/libopenvr_api.so`（Linux 環境）
3. 実行ファイルと同じディレクトリ（Linux: `libopenvr_api.so`、Windows: `openvr_api.dll`）
4. OS 標準のライブラリ検索パス

Steam Frame 以外の ARM64 Linux 環境で見つからない場合や、独自のライブラリへ差し替えたい場合は、[docs/building-openvr-api-aarch64.md](docs/building-openvr-api-aarch64.md) を参照してください。

## ビルド・テスト・実機検証

### ローカルでのビルドとテスト

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo run -p poyo-frame-utils -- --mode desktop --mock
cargo run -p poyo-frame-utils -- diagnose --json
```

Windows 環境から `aarch64-unknown-linux-gnu` 向けのクロスチェックを行う場合:

```powershell
rustup target add aarch64-unknown-linux-gnu
cargo check --workspace --all-targets --target aarch64-unknown-linux-gnu
cargo clippy --workspace --all-targets --target aarch64-unknown-linux-gnu -- -D warnings
```

### Flatpak 配布と Steam Frame 実機での確認

単一ファイル形式の `.flatpak` パッケージ（`io.github.poyotoron.FrameUtils`）は、`flatpak install --user poyo-frame-utils-<version>-aarch64.flatpak` でインストールできます（バイナリから作成する場合は `packaging/flatpak/build-bundle.sh` を使用します）。

Flatpak での導入手順、単体 ARM64 バイナリ（`aarch64-unknown-linux-gnu`）の転送、`diagnose --json` の実行、マニフェスト登録、VR 内での動作確認手順は [docs/install.md](docs/install.md) および [docs/device-verification.md](docs/device-verification.md) を参照してください。

## ライセンス

[MIT License](LICENSE) のもとで公開しています。
同梱フォントおよび依存クレートのライセンス表記は [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) にまとめています。
