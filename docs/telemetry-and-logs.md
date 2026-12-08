# 動作情報・システム情報・ログ

## 動作情報

バッテリーや温度などを `sysfs` から読み取って表示する画面です。値は読むだけで、書き込みはしません。

![動作情報の画面](images/fu-telemetry.png){ .shot loading=lazy }

| 読み取る場所 | 表示する内容 |
|---|---|
| `/sys/class/hwmon/*` | `name`、`*_label`、温度（`temp*`）、ファン（`fan*`）、電力（`power*`）、電圧（`in*`）、電流（`curr*`） |
| `/sys/class/power_supply/*` | 残量、状態、温度、電流と電圧（ある場合） |
| `/sys/class/backlight/*` | バックライトの値 |
| `/sys/class/leds/*backlight*` | バックライト用 LED の値 |

- 端末にないノードはエラーにせず、表示しません。
- ダッシュボードを開いている間は、最大で 1 秒に 2 回更新します。閉じている間は 5 秒に 1 回以下に抑え、バッテリーの消費を減らします。

## システム情報

端末とソフトウェアの情報を表示します。

| 項目 | 取得元 |
|---|---|
| 端末のバージョン情報 | `/usr/share/deckard/version`（`KEY=VALUE` 形式） |
| カーネル | `uname` |
| OS | `/etc/os-release` |
| SteamVR ランタイム | 解決したランタイムのパス（Steam Frame では `/opt/steamvr`） |
| OpenVR | 接続の状態 |
| 端末のモデル | `steamos-manager` の `DeviceModel` |

`/usr/share/deckard/mesavars.sh` は、読み取り専用で中身を表示できます。端末情報ディレクトリの場所は `--deckard-dir` で変えられます。

![システム情報とログの画面](images/fu-system-logs.png){ .shot loading=lazy }

## ログ

ログディレクトリにあるファイルを一覧にして表示します。

- 各ファイルは末尾の 256 KB を読み込みます。
- 「ログを更新」で読み直します。自動では更新しません。
- 検索欄の文字列で絞り込めます。

ログディレクトリは、`openvrpaths.vrpath` の `log` と `~/.local/share/Steam/logs` から探します。`--steam-logs` で指定することもできます。

## ログの書き出し

「ログをエクスポート」を押すと、ログを `.tar.gz` にまとめて書き出します。

- 書き出し先は `~/Downloads` です。ない場合は、データディレクトリの `exports` に書き出します。
- アーカイブには、システム情報をまとめた `system-info.json` も入ります。
- 「ホームパスとユーザー名を隠す」がオン（既定）のときは、次の情報を伏せて書き出します。
    - ホームディレクトリのパス
    - ユーザー名
    - `/usr/share/deckard/version` の `USER=` と `MACHINE=` の値

!!! warning "共有する前に中身を確認してください"
    伏せるのは上の情報だけです。ログをほかの人に渡す前に、ほかに見せたくない情報が入っていないか確かめてください。
