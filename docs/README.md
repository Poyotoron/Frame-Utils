# ドキュメントの編集

このディレクトリは、MkDocs（Material for MkDocs）で作るドキュメントサイトの原稿です。このファイル自体はサイトに含めません（`mkdocs.yml` の `exclude_docs` で除外しています）。

## ローカルで確認する

Python 3 を用意し、リポジトリのルートで次を実行します。

```bash
pip install -r docs/requirements.txt
mkdocs serve
```

表示された URL（通常は `http://127.0.0.1:8000/Frame-Utils/`）をブラウザで開くと、編集内容がすぐに反映されます。

公開前には、警告をエラーとして扱うビルドが通ることを確かめてください。CI でも同じコマンドを使います。

```bash
mkdocs build --strict
```

出力先の `site/` はコミットしません。

フッターの「対応バージョン」には、環境変数 `PACKAGE_VERSION` の値が入ります。指定しないときは `dev` になります。CI では `Cargo.toml` の `[workspace.package]` の `version` を使います。

## ファイルの構成

| パス | 内容 |
|---|---|
| `mkdocs.yml`（リポジトリのルート） | サイトの設定とナビゲーション |
| `docs/*.md` | 各ページ |
| `docs/images/` | スクリーンショット |
| `docs/stylesheets/extra.css` | 配色などの追加スタイル |
| `docs/overrides/` | テーマのテンプレートの上書き |
| `docs/requirements.txt` | ビルドに使う Python パッケージ |

ページを追加したら、`mkdocs.yml` の `nav` にも追加してください。

## スクリーンショットを差し替える

画像は `docs/images/` に `fu-<画面名>.png` の名前で置き、ページからは次の形で参照します。

```markdown
![説明](images/fu-steamvr-dark.png){ .shot loading=lazy }
```

差し替えの手順は次のとおりです。

1. Windows などで、モックを使ってアプリを起動します。

    ```bash
    cargo run -p poyo-frame-utils -- --mode desktop --mock --lang ja
    cargo run -p poyo-frame-utils -- --mode desktop --mock --lang ja --theme light
    ```

2. ウィンドウ（1280×800）を画面ごとにキャプチャします。
3. 同じファイル名で `docs/images/` に上書きします。ファイル名を変えたときは、参照しているページも直してください。
4. `mkdocs build --strict` で、リンク切れの警告が出ないことを確かめます。

キャプチャに個人のパスやユーザー名が写っていないか、保存前に確認してください。
