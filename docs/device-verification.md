# Steam Frame 実機での検証手順

Steam Frame（SteamOS ARM64）実機へ `aarch64-unknown-linux-gnu` 版の `poyo-frame-utils` を転送し、環境診断と VR 内オーバーレイの動作を確認する手順です。

## 1. 事前準備

- Steam Frame 側で開発者モードを有効にし、SSH で接続できる状態にしておきます。
- リリースビルドまたは CI 成果物の `poyo-frame-utils` バイナリを用意します。

## 2. バイナリの転送と環境診断

手元の PC から Steam Frame へバイナリを転送し、実行権限を付与して `diagnose --json` を実行します。

```bash
ssh <device> 'mkdir -p ~/poyo-frame-utils'
scp target/release/poyo-frame-utils <device>:~/poyo-frame-utils/
ssh <device> 'chmod +x ~/poyo-frame-utils/poyo-frame-utils'
ssh <device> '~/poyo-frame-utils/poyo-frame-utils diagnose --json'
```

`openvr.lib_path` が `null` の場合は、[docs/building-openvr-api-aarch64.md](building-openvr-api-aarch64.md) の手順に従って `libopenvr_api.so` を確認・配置してください（Steam Frame では通常 `/usr/lib/libopenvr_api.so` が自動検出されます）。

なお、SSH セッションには通常 `DISPLAY` / `WAYLAND_DISPLAY` が設定されていないため、`diagnose` と `register-manifest` は SSH から実行でき、`--mode desktop` の起動確認は端末側のデスクトップまたは Gamescope 環境で行います。

### `diagnose --json` で確認する項目

- `openvr`: `lib_path` が解決され、`interfaces`（`IVRSystem`、`IVRSettings`、`IVROverlay`、`IVRApplications`）が `true` になっていること
- `paths`: `vrpath`、`steamvr_settings`、`vrpreferences`、`deckard_dir`、`steam_logs`、`runtime` の解決元と確認済み候補
- `schema`: `files_scanned`（`driver_cv` や `frame_hmd_additional.vrsettings` を含むか）と `key_count`
- `steamos_manager`: `bus`（`session`）、`device_model`、検出された `interfaces`
- `sysfs`: `hwmon`、`power_supply`、`backlight`、`leds` の検出件数
- `deckard`: `version` の取得結果

## 3. `.vrmanifest` の登録と起動確認

OpenVR が起動している状態でマニフェストを登録し、再度 `diagnose --json` で `manifest.registered` が `true` になることを確認します。あわせて `~/.local/share/Steam/logs/vrserver.txt` に `Skipping` などの登録エラーが出ていないかも確認します。

```bash
ssh <device> '~/poyo-frame-utils/poyo-frame-utils register-manifest'
ssh <device> '~/poyo-frame-utils/poyo-frame-utils diagnose --json'
```

登録を解除するときは `unregister-manifest` を実行します。

## 4. VR 内での手動確認チェックリスト

1. **ダッシュボード表示と操作性**
   - SteamVR ダッシュボードに「Poyo's Frame Utils」のタブが表示される。
   - 文字やボタンが読みやすく、コントローラのポインタとスクロール、テキスト入力時の VR キーボード呼び出しが動作する。
   - ダークモード／ライトモードおよび日本語／英語のライブ切替で表示崩れや文字化けがない。
2. **SteamVR 設定と安全機能**
   - 接続中の書き込み経路がライブ表示になっており、`Live` 設定の変更が反映される。
   - 視覚影響のあるライブ変更で 15 秒カウントダウンが表示され、保持しなければ元の値へ自動復帰する。
   - 変更前にバックアップが作られ、復元および元に戻す操作が機能する。
3. **SteamOS / ハードウェア制御**
   - `steamos-manager` の設定項目が端末から取得した上下限・選択肢で操作でき、未知のプロパティや読み取り専用項目は変更不可になっている。
   - `sysfs` テレメトリ（`hwmon`、`power_supply`、`backlight`、`leds`）の読み取り表示、VR 明るさ案内（`steamvr.analogGain`）、ログ閲覧・マスク付きエクスポートが動作する。

PR を作成する際は、`diagnose --json` の出力要約、マニフェスト登録結果、および上記項目の確認結果を記録してください。
