# `aarch64-linux-gnu` 向け `libopenvr_api.so` のビルドと配置手順

**Poyo's Frame Utils** には OpenVR の共有ライブラリ（`libopenvr_api.so` / `openvr_api.dll`）を同梱していません。
Steam Frame（SteamOS ARM64）では `/usr/lib/libopenvr_api.so`（`/opt/steamvr/bin/linuxarm64/libopenvr_api.so` へのリンク）が OS に標準で入っているため、通常は追加作業なしで動作します。
この手順は、ほかの ARM64 Linux 環境で `libopenvr_api.so` が見つからない場合や、独自にビルドしたライブラリへ差し替えたい場合に使用します。

## 1. 端末に既存のライブラリがないか先に確認する

まず端末上で、`poyo-frame-utils` に同梱の診断コマンドや検索で既存の `libopenvr_api.so` がないか確かめます。

```bash
./poyo-frame-utils diagnose --json
find ~/.local/share/Steam /opt/steamvr /usr -name 'libopenvr_api.so' 2>/dev/null
```

見つかった場合は、実行ファイルと同じディレクトリに置くか、`--openvr-lib` でそのパスを指定すればビルドは不要です。

## 2. OpenVR SDK から `libopenvr_api.so` をビルドする

ARM64 Linux 環境（開発者モードを有効にした Steam Frame 実機、または ARM64 Linux コンテナ／ホスト）で、`cmake` と C++ コンパイラ（`g++` または `clang++`）を用意して共有ライブラリをビルドします。

```bash
git clone https://github.com/ValveSoftware/openvr.git
cd openvr
cmake -B build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED=1
cmake --build build -j"$(nproc)"
```

出力された共有ライブラリ（例: `build/bin/linuxarm64/libopenvr_api.so` または `build/src/libopenvr_api.so`）を確認します。ビルド先のサブディレクトリ名は OpenVR SDK の版や環境により異なる場合があるため、`find build -name 'libopenvr_api.so'` で実ファイルのパスを確認してください。

なお、OpenVR SDK は **BSD-3-Clause ライセンス** です。ビルドした `libopenvr_api.so` を自分の環境外へ再配布する場合は、OpenVR SDK に含まれる `LICENSE` の条件に従ってください。

## 3. 配置とアプリへの指定方法

`poyo-frame-utils` は次の順でライブラリを探します。

1. `--openvr-lib <パス>`、環境変数 `FRAME_UTILS_OPENVR_LIB`、または `config.toml` の `[paths] openvr_lib`
2. `<vrpath.runtime[*]>/bin/linuxarm64/libopenvr_api.so`
3. 実行ファイル（`poyo-frame-utils`）と同じディレクトリにある `libopenvr_api.so`
4. OS 標準の動的ローダ探索パス

最も手軽な配置方法は、`poyo-frame-utils` と同じディレクトリに `libopenvr_api.so` を置く方法です。別ディレクトリに置いた場合は、次のように明示指定して起動します。

```bash
FRAME_UTILS_OPENVR_LIB=/path/to/libopenvr_api.so ./poyo-frame-utils
# または
./poyo-frame-utils --openvr-lib /path/to/libopenvr_api.so
```

配置後に `./poyo-frame-utils diagnose --json` を実行し、`openvr.lib_path` と `openvr.interfaces` が期待どおり認識されるかを確認してください。
