# SteamOS とハードウェア

SteamOS の `steamos-manager` を通して、GPU や CPU などの設定を確認・変更する画面です。Linux でだけ使えます。

![SteamOS とハードウェアの画面](images/fu-hardware.png){ .shot loading=lazy }

## 接続先

- `steamos-manager` の D-Bus サービス `com.steampowered.SteamOSManager1` に、**セッションバス**で接続します。システムバスには接続しません。
- オブジェクトパス `/com/steampowered/SteamOSManager1` 以下を調べ、端末にあるインターフェースとプロパティだけを表示します。
- 使っているバスと `Manager2.DeviceModel` を、画面と `diagnose` に表示します。
- サービスが見つからないときは、この画面の内容を畳み、「この端末では利用できません」と 1 行だけ表示します。
- D-Bus の呼び出しは 2 秒でタイムアウトします。
- `steamos-manager` の読み書きはバックグラウンドスレッドで行うため、画面の描画を止めません。編集画面で制約を読み込む間は「読み込み中…」を表示し、「端末機能を再読み込み」ボタンから一覧と現在値を再取得できます。

## 変更できる項目

各行にカーソルを合わせるか編集ダイアログを開くと、項目の意味や値を増減したときの影響を確認できます。読み取り専用や未知の項目でも、機能 ID やインターフェースなどのメタデータを確認できます（[詳細ヘルプ](steamvr-settings.md#setting-help)）。

| インターフェース | プロパティ | 入力のしかた |
|---|---|---|
| `GpuPerformanceLevel1` | `GpuPerformanceLevel` | `AvailableGpuPerformanceLevels` の中から選ぶ |
| `GpuPerformanceLevel1` | `ManualGpuClock` | `ManualGpuClockMin` 〜 `ManualGpuClockMax` の範囲で指定 |
| `PerformanceProfile1` | `PerformanceProfile` | `AvailablePerformanceProfiles` の中から選ぶ |
| `CpuBoost1` | `CpuBoostState` | 端末が報告する値 |

端末にある場合だけ表示する任意の許可項目は次のとおりです。

- `TdpLimit1`（`TdpLimit`）：`TdpLimitMin` 〜 `TdpLimitMax` の範囲で指定
- `FanControl1`（`FanControlState`）：`AvailableFanControlStates`、または既定の選択肢（`0` / `1`）から選ぶ
- `BatteryChargeLimit1`（`MaxChargeLevel`）：0〜100% で指定（`SuggestedMinimumLimit` 未満にするには安全ロック解除と確認が必要）

上限・下限と選択肢は、端末から読み取ります。名前の決まりは次のとおりです。

- 上限・下限：`<Name>Min` と `<Name>Max`
- 選択肢：`Available<Name>s`

範囲や選択肢の外の値は入力できません。

### 各項目の意味と変化

| 項目 | 意味 | 上げる・性能寄り・ON にすると | 下げる・省電力寄り・OFF にすると |
|---|---|---|---|
| `GpuPerformanceLevel` | GPU 動作モードの切り替え | 高性能・手動設定寄りにすると高い描画性能を維持しやすい一方、発熱と消費電力が増えます | 自動・省電力寄りにすると発熱とバッテリー消費を抑えやすい一方、負荷の急増に追従しにくくなることがあります |
| `ManualGpuClock` | 手動時の GPU クロック周波数（MHz） | 描画処理の余裕が増える一方、消費電力と発熱が増えます | 発熱と電力消費を抑えられる一方、重い場面でフレームレートが落ちやすくなります |
| `PerformanceProfile` | 端末全体の電力・性能プロファイル | 性能寄りプロファイルでは処理性能を優先し、発熱・ファン音・消費電力が増えます | 省電力寄りプロファイルではバッテリー持ちと静音性を優先し、ピーク性能が抑えられます |
| `CpuBoostState` | CPU ブースト機能の有効／無効 | ON にすると一時的な高負荷時の処理速度が上がりますが、発熱と電力消費が増えます | OFF にすると消費電力と温度を抑えられますが、最大処理速度が下がります |
| `TdpLimit1` | 端末の許容消費電力（TDP）上限（端末対応時） | 持続的な CPU/GPU 性能が伸びる一方、発熱・ファン音・バッテリー消費が増えます | バッテリー駆動時間と静音性が伸びる一方、高負荷時の性能上限が下がります |
| `FanControl1` | 冷却ファンの動作モードや速度（端末対応時） | 強め・性能寄りにすると冷却能力が上がってサーマルスロットリングを防ぎやすい一方、ファン音が大きくなります | 静か・抑えめにすると動作音を抑えられる一方、本体温度が上がりやすくなります |
| `BatteryChargeLimit1` | 充電を止めるバッテリー残量の上限（端末対応時） | 1 回の充電で長く使える一方、高充電状態の維持によるバッテリー劣化が早まりやすくなります | バッテリーの寿命を延ばしやすい一方、1 回あたりの駆動時間が短くなります |

## 詳細モードでだけ変更できる項目

次の項目は、[アプリ設定](app-settings.md) で「詳細モード」をオンにし、警告を確認したときだけ変更できます。

| インターフェース | プロパティ | 入力のしかた |
|---|---|---|
| `CpuScaling1` | `CpuScalingGovernor` | `AvailableCpuScalingGovernors` の中から選ぶ |
| `CpuScheduler1` | `CpuScheduler` | `AvailableCpuSchedulers` の中から選ぶ |

### 各項目の意味と変化

| 項目 | 意味 | 性能寄り・応答優先の設定にすると | 省電力寄り・標準設定にすると |
|---|---|---|---|
| `CpuScalingGovernor` | CPU 周波数をどの基準で増減させるかの制御方針 | `performance` などの性能寄りにするとクロックを高く保ちフレーム安定性に有利ですが、消費電力と発熱が増えます | `schedutil` や `powersave` などの標準・省電力寄りにすると電力効率が良くなりますが、負荷変動直後の応答がわずかに遅れることがあります |
| `CpuScheduler` | CPU へのタスク割り当て方式 | ゲームや低遅延向けのスケジューラを選ぶとフレーム安定性が改善する場合がある一方、電力消費や一部アプリでの相性差が出ることがあります | 標準スケジューラに戻すと互換性と安定性を保ちやすくなります |

## 読み取り専用の項目

次の項目は値を表示するだけで、書き込みません。

- `WifiPowerManagement1`（`WifiPowerManagementState`。値の意味が確定していないため）
- `WifiBackend1`
- `SessionManagement1`
- `Manager2`
- そのほか、アプリが知らないインターフェースやプロパティ

## 呼び出さないメソッド

`steamos-manager` の D-Bus メソッドは、どれも呼び出しません。たとえば次のものです。

- `FactoryReset1`
- `Storage1`
- `UpdateBios1`
- `SessionManagement1.SwitchTo*`

## 変更の記録と取り消し

ここで変更した値は、変更ジャーナルに記録されます。[バックアップと変更履歴](presets-and-backups.md#undo) の画面から取り消せます。

## 画面の明るさ

ディスプレイの明るさ（`backlight` と `leds`）は表示だけで、アプリからは変更しません。VR 空間の明るさを変えたいときは、[SteamVR 設定](steamvr-settings.md) の `steamvr.analogGain`（アナログゲイン）を使ってください。
