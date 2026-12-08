# インストールと起動

## Steam Frame への配置

### Flatpak パッケージでインストールする場合

リリースの `poyo-frame-utils-<version>-aarch64.flatpak` を端末へコピーするかダウンロードし、`flatpak install` でインストールします。

```bash
flatpak install --user -y poyo-frame-utils-<version>-aarch64.flatpak
```

- 起動：`flatpak run io.github.poyotoron.FrameUtils`
- 環境診断：`flatpak run io.github.poyotoron.FrameUtils diagnose --json`
- ダッシュボード登録：`flatpak run io.github.poyotoron.FrameUtils register-manifest`（マニフェストはホストから参照できる `~/.local/share/poyo-frame-utils/manifest/poyo-frame-utils.vrmanifest` に生成され、`/usr/bin/flatpak run io.github.poyotoron.FrameUtils` を起動コマンドとして書き込みます）

ソースまたはビルド済みバイナリから `.flatpak` を作成する場合は、`packaging/flatpak/build-bundle.sh` を使えます。

### 単体バイナリのアーカイブを使う場合

リリースの `poyo-frame-utils-<version>-aarch64-linux-gnu.tar.gz` を展開し、実行ファイル `poyo-frame-utils` を任意のディレクトリに置きます。ここでは `~/poyo-frame-utils/` に置く例で説明します。

```bash
mkdir -p ~/poyo-frame-utils
tar -xzf poyo-frame-utils-<version>-aarch64-linux-gnu.tar.gz -C ~/poyo-frame-utils
chmod +x ~/poyo-frame-utils/poyo-frame-utils
```

PC から SSH で転送する手順は、[Steam Frame 実機での検証](device-verification.md) にまとめています。

## `libopenvr_api.so` の確認

アーカイブには OpenVR のライブラリが入っていません。Steam Frame では `/usr/lib/libopenvr_api.so`（実体は `/opt/steamvr/bin/linuxarm64/libopenvr_api.so`）が標準で入っており、そのまま読み込まれます。

アプリは次の順でライブラリを探します。

1. `--openvr-lib`、環境変数 `FRAME_UTILS_OPENVR_LIB`、`config.toml` の `[paths]` の `openvr_lib`
2. `<vrpath.runtime[*]>/bin/linuxarm64/libopenvr_api.so`
3. 実行ファイルと同じディレクトリ（Linux は `libopenvr_api.so`、Windows は `openvr_api.dll`）
4. OS 標準の動的ローダーの探索パス

読み込めているかは、`diagnose` で確かめます。

```bash
~/poyo-frame-utils/poyo-frame-utils diagnose --json
```

出力の `openvr.lib_path` にパスが入り、`openvr.interfaces` の各項目が `true` なら読み込めています。見つからない場合は [OpenVR ライブラリのビルドと配置](building-openvr-api-aarch64.md) を参照してください。

## ダッシュボードへの登録

SteamVR のダッシュボードにタブとして出すには、`.vrmanifest` を登録します。SteamVR が起動している状態で実行してください。

```bash
~/poyo-frame-utils/poyo-frame-utils register-manifest
```

- マニフェストはデータディレクトリの `manifest/poyo-frame-utils.vrmanifest` に、実行ファイルの絶対パスを入れて生成されます。
- `--autolaunch` を付けると、SteamVR の起動時に自動で起動するよう登録します。
- 結果は標準出力に表示され、`diagnose` の `manifest.registered` にも記録されます。

登録を解除するときは、次を実行します。

```bash
~/poyo-frame-utils/poyo-frame-utils unregister-manifest
```

!!! warning "実行ファイルを移動したとき"
    マニフェストには実行ファイルの絶対パスが入っています。実行ファイルを別の場所へ移したら、`register-manifest` をもう一度実行してください。

## 起動方法

```text
poyo-frame-utils [--mode auto|overlay|desktop] [--mock] [--lang ja|en] [--theme dark|light]
                 [--openvr-lib <path>] [--vrpath <file>] [--steamvr-settings <file>]
                 [--vrpreferences <file>] [--deckard-dir <dir>] [--steam-logs <dir>]
poyo-frame-utils register-manifest [--autolaunch]
poyo-frame-utils unregister-manifest
poyo-frame-utils diagnose [--json]
```

| オプション | 内容 |
|---|---|
| `--mode auto|overlay|desktop` | 動作モード。既定は `auto`。違いは [はじめに](index.md#modes) を参照 |
| `--mock` | 合成データを使うモックで起動します。画面の確認用です |
| `--lang ja|en` | 表示言語を指定します |
| `--theme dark|light` | テーマを指定します |
| `--openvr-lib <path>` | OpenVR ライブラリのパス |
| `--vrpath <file>` | `openvrpaths.vrpath` のパス |
| `--steamvr-settings <file>` | `steamvr.vrsettings` のパス |
| `--vrpreferences <file>` | `vrpreferences.json` のパス（閲覧専用で読み込みます） |
| `--deckard-dir <dir>` | 端末情報ディレクトリ（既定の探索先は `/usr/share/deckard/`、Flatpak 内では `/run/host/usr/share/deckard/`） |
| `--steam-logs <dir>` | Steam のログディレクトリ |

| サブコマンド | 内容 |
|---|---|
| `register-manifest [--autolaunch]` | `.vrmanifest` を生成して OpenVR に登録します |
| `unregister-manifest` | 登録を解除します |
| `diagnose [--json]` | 環境を調べて結果を出力します。引数の誤り以外では、常に終了コード 0 で終わります |

## パスと設定の優先順位 { #path-priority }

### パス

各パスは、次の順に最初に見つかったものを使います。

1. CLI のオプション
2. 環境変数
3. `config.toml` の `[paths]`
4. 自動探索の候補

| 項目 | CLI | 環境変数 | `[paths]` のキー |
|---|---|---|---|
| OpenVR ライブラリ | `--openvr-lib` | `FRAME_UTILS_OPENVR_LIB` | `openvr_lib` |
| `openvrpaths.vrpath` | `--vrpath` | `FRAME_UTILS_VRPATH` | `vrpath` |
| `steamvr.vrsettings` | `--steamvr-settings` | `FRAME_UTILS_STEAMVR_SETTINGS` | `steamvr_settings` |
| `vrpreferences.json` | `--vrpreferences` | `FRAME_UTILS_VRPREFERENCES` | `vrpreferences` |
| 端末情報ディレクトリ | `--deckard-dir` | `FRAME_UTILS_DECKARD_DIR` | `deckard_dir` |
| Steam ログ | `--steam-logs` | `FRAME_UTILS_STEAM_LOGS` | `steam_logs` |

主な自動探索の候補は次のとおりです。

- `openvrpaths.vrpath`：Linux は `$XDG_CONFIG_HOME/openvr/openvrpaths.vrpath`、次に `~/.config/openvr/openvrpaths.vrpath`。Windows は `%LOCALAPPDATA%\openvr\openvrpaths.vrpath`
- `steamvr.vrsettings`：`openvrpaths.vrpath` の `config` が指すディレクトリ（Steam Frame では `~/.config/openvr/config/steamvr.vrsettings`）、次に `~/.local/share/Steam/config/steamvr.vrsettings`、`~/.steam/steam/config/steamvr.vrsettings`
- SteamVR ランタイム：`openvrpaths.vrpath` の `runtime`（Steam Frame では `/opt/steamvr`）
- Steam ログ：`openvrpaths.vrpath` の `log`、次に `~/.local/share/Steam/logs`
- `vrpreferences.json`：自動では探しません。明示的に指定したときだけ読み込みます

見つからなかった項目は、関係する画面に「未検出」と、確認した候補、指定方法が表示されます。

### 言語とテーマ

| 項目 | 優先順位 |
|---|---|
| 言語 | `--lang` > `config.toml` の `[ui] lang` > OS のロケール > `en` |
| テーマ | `--theme` > `config.toml` の `[ui] theme` > `dark` |

### `config.toml` の場所と例

| OS | 設定ファイル | データディレクトリ |
|---|---|---|
| Linux | `$XDG_CONFIG_HOME/poyo-frame-utils/config.toml` | `$XDG_DATA_HOME/poyo-frame-utils/` |
| Windows | `%APPDATA%\poyo-frame-utils\config\config.toml` | `%APPDATA%\poyo-frame-utils\data\` |

```toml
[ui]
lang = "ja"
theme = "dark"

[paths]
openvr_lib = "/usr/lib/libopenvr_api.so"
steam_logs = "/home/<user>/.local/share/Steam/logs"
```

`[ui]` は、アプリ設定の画面で言語やテーマを切り替えると自動で書き込まれます。
