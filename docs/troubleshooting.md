# 困ったときは

## OpenVR が見つからない

画面上部に `libopenvr_api.so not found` のようなバナーが出て、デスクトップウィンドウで起動した場合です。

![OpenVR を読み込めなかったときのバナー](images/fu-fallback-banner.png){ .shot loading=lazy }

1. `diagnose --json` を実行し、`openvr.searched_paths` に並んだ探索先を確認します。
2. Steam Frame では `/usr/lib/libopenvr_api.so` があるか確認します。
3. 別の場所にある場合は、`--openvr-lib` か環境変数 `FRAME_UTILS_OPENVR_LIB` でパスを指定します。
4. ライブラリがない環境では、[OpenVR ライブラリのビルドと配置](building-openvr-api-aarch64.md) の手順で用意します。

ライブラリはあるのに SteamVR が起動していない場合も、同じようにデスクトップウィンドウで起動します。SteamVR を起動してから、もう一度起動してください。

`--mode overlay` で起動した場合はフォールバックせず、エラーメッセージを出して終了します。

## ダッシュボードにタブが出ない

1. SteamVR を起動した状態で `register-manifest` を実行したか確認します。
2. `diagnose --json` の `manifest.registered` が `true` か確認します。`false` なら `manifest.error` に理由が入っています。
3. `~/.local/share/Steam/logs/vrserver.txt` を開き、`poyo-frame-utils.vrmanifest` や `poyo.frameutils` の近くに `Skipping` が出ていないか確認します。
    - `Skipping` が出ている場合は、マニフェストの実行ファイルのパスが正しいか確認してください。実行ファイルを移動したときは、`register-manifest` をもう一度実行します。
4. ログはアプリの「システム情報とログ」画面でも、検索欄に `Skipping` と入れて探せます。

## 「外部でファイルが変更されました」と出る

アプリが `steamvr.vrsettings` などを読み込んだあとに、SteamVR やほかのツールがそのファイルを書き換えた場合に出ます。上書きを防ぐため、書き込みは中断されています。

ファイルを読み直してから、もう一度変更してください。SteamVR が起動しているなら、OpenVR に接続した状態で操作すると、この競合は起きません。

## 「未検出」と表示される

必要なファイルやディレクトリが見つからなかった項目です。表示には、確認した候補と指定方法が出ています。CLI のオプション、環境変数、`config.toml` の `[paths]` のどれかで場所を指定してください。詳しくは [インストールと起動](install.md#path-priority) を参照してください。

## `diagnose --json` の見方

`diagnose` は環境を調べて結果を出力します。引数の誤り以外では、常に終了コード 0 で終わります。

| キー | 内容 | 確認すること |
|---|---|---|
| `openvr` | `searched_paths`（探索先）、`lib_path`、`init_error`、`interfaces` | `lib_path` が `null` でないか。`interfaces` の各項目が `true` か |
| `paths` | 各パスの `resolved`、`source`（どこで決まったか）、`candidates_checked` | 期待どおりのパスに解決しているか |
| `schema` | `files_scanned`（読み込んだ定義ファイル）、`key_count` | `driver_cv` や `frame_hmd_additional.vrsettings` が含まれているか |
| `manifest` | `path`、`registered`、`error` | `registered` が `true` か |
| `steamos_manager` | `bus`、`interfaces`、`device_model` | `bus` がセッションバスか。インターフェースが見つかっているか |
| `sysfs` | `hwmon`、`power_supply`、`backlight`、`leds` の件数 | 0 件の項目がないか |
| `deckard` | `version` | 端末のバージョン情報が読めているか |

## SSH から使うとき

SSH のセッションには、通常 `DISPLAY` や `WAYLAND_DISPLAY` がありません。

- `diagnose` と `register-manifest` / `unregister-manifest` は SSH から実行できます。
- `--mode desktop` は SSH からは起動できません。端末のデスクトップか Gamescope の環境で起動してください。
- `steamos-manager` はセッションバスに接続するため、SSH のセッションからは見えない場合があります。
