# Windows UI driverの設計

testerの運用手順: [`../../agents/winui3-e2e.md`](../../agents/winui3-e2e.md)。この設計が（構造上ではなく）運用上踏襲する、AppKitの先例: [`../../agents/appkit-e2e.md`](../../agents/appkit-e2e.md)、[`../../../tools/macos-ui-driver/README.md`](../../../tools/macos-ui-driver/README.md)。

共通のplanのコンパイルとcache、視覚の確認点、結果の分類のorchestration、animationの取得の手順の方針は、backendに依存しない [`native_e2e_orchestration_design.md`](native_e2e_orchestration_design.md) に属する。この文書は、Windowsのadapter固有の責務を保ち、共通のorchestrationを重複して書かない。

## 1. 責務

`tools/windows-ui-driver/windows-ui-driver.ps1` は、リポジトリが所有する薄いPowerShellのadapterである。リポジトリに、Windows native E2Eのための、安定した、versionを持つコマンド群を提供し、UI Automation（UIA）の問い合わせ・操作、実際のマウス・キーボード入力、screenshotの取得を、すべて外部のMicrosoft `winapp` CLI（`winapp ui ...`）に委ねる。範囲を限ったプロセス内の例外は、ちょうど3つある。取り消し専用の `touch-cancel` コマンド（§4.1）、時刻付きのanimation用 `capture-sequence` コマンド（§4.2）、中ボタン1回の `point-click --button middle`（§4.3）である。

adapterが所有するもの:

- リポジトリ向けの安定したコマンド名と、JSONの応答の形
- プロセスの起動・終了
- HWNDの列挙と、決定的なWindowのidentity（PID、title、位置とサイズ）
- foregroundの要求*と*foregroundの確認（要求自身の戻り値は決して信用しない）
- Windowのbounds、DPI、モニターの情報
- nativeのWindowの移動・サイズ変更（決定的な配置のためであり、製品の操作のテストではない）
- `winapp --json` の結果と、`winapp` の失敗の分類の、1つの固定のエラー分類への正規化
- `winapp` に、取り消された接触のコマンドがないために必要な、範囲を限った `touch-cancel` のnative touchの刺激
- `winapp` に中ボタンのコマンドがない間必要な、範囲を限った中ボタンの `point-click` の刺激
- コマンドごとのプロセスの起動に数秒かかるために必要な、範囲を限った `capture-sequence` の時刻付きの取得（click、UIAの読み取り、Windowの取得を数百ms間隔で行う）
- 外部backendの実行ファイルの解決。`ELWINDUI_WINAPP_PATH` による上書きが指してよいのは、contractテスト用の偽物、または承認済みの `puchinya/winappCli` forkのビルドだけである

adapterが `winapp ui` に委ねるもの: UIA treeの調査、検索、invoke、focus、値・プロパティの読み取り、待機条件、実際のマウス入力（click・drag）、実際のキーボード入力、screenshotの取得（popup・overlayの取得を含む）。これらのいずれも再実装しない。

## 2. リポジトリのadapterと外部の `winapp` の所有の境界

`winapp` は、Microsoftが保守する外部のtool（`winget install Microsoft.winappcli --source winget`）である。このリポジトリに同梱せず、登録せず、adapterが自動でinstallすることもない。`winapp` がない場合は、正確なinstallコマンドとともに `tool_error` として報告する。adapterは、他の自動操作の仕組みへfallbackしてはならない（Pythonの `uiautomation`、CUA、pywinauto/FlaUI/WinAppDriver/Appium、2つ目のCOM UIA treeの走査は、いずれも使わない）。

`doctor` は、`winapp --version`、解決した `winapp_path`、その `winapp_sha256`（WindowsAppsの実行の別名のように、pathのhashを取れないときはnull）を記録する。これにより、外部のtool自身の挙動が変化しても、証拠を解釈できる。また、`winapp ui drag --help` から `capabilities.drag_duration_ms`（`true`/`false`。helpの調査に失敗したときは `"unknown"`）と、`capabilities.middle_click: "driver-exception"`（§4.3）を報告する。所要時間に対応しないことは注記であり、doctorの失敗ではない。注記は、承認済みのforkと `ELWINDUI_WINAPP_PATH` を案内する。`doctor` が、環境の調査だけから、実際のマウス入力の能力を主張することはない。その能力を証明するのは、アプリケーションの事後条件が変わった実際のcaseだけである（§5を参照）。

adapterは、外部の `winapp` のstdout/stderrを取得する。両方のstreamを並行して読み出さなければならない（プロセスの開始直後、終了を待つ前に、両方に `ReadToEndAsync()` を行う）。redirectしたstdout/stderrへの、順次の `ReadToEnd()` は禁止する。adapterが一方のEOFを待ってblockしている間に、もう一方がOSのpipeを満たす可能性があるためである。これは、対象のアプリケーションのstdout/stderrをまったく取得しない `Cmd-Launch`（§7）とは、意図して異なる所有モデルである。`Invoke-WinApp` は、短時間だけ動く外部backend自身の出力を、driverのJSON結果の一部として取得する。`Cmd-Launch` は、長時間動く起動したアプリケーションの出力を、そもそもredirectしない。

## 3. Win32のhelperの境界

adapterが埋め込むのは、自身が所有する操作に必要な最小限のP/Invokeだけである。

- 常に使うもの: `EnumWindows`、`GetWindowThreadProcessId`、`IsWindowVisible`、`IsWindowEnabled`、`GetWindowTextW`、`GetWindowRect`、`GetForegroundWindow`、`ShowWindowAsync`、`SetForegroundWindow`、`SetWindowPos`/`MoveWindow`、`GetDpiForWindow`、`MonitorFromWindow`、`GetMonitorInfoW`、`OpenInputDesktop`。
- `touch-cancel` だけ: Windows 10 1809以降の合成ポインタAPI `CreateSyntheticPointerDevice`/`InjectSyntheticPointerInput`/`DestroySyntheticPointerDevice` と、旧来の `InitializeTouchInjection`/`InjectTouchInput` のfallback。
- `capture-sequence` だけ: `SetProcessDpiAwarenessContext`、`SetCursorPos`、`mouse_event`（`click` の手順ごとに左click 1回）。
- `point-click --button middle` だけ: `SetThreadDpiAwarenessContext`/`GetThreadDpiAwarenessContext`/`AreDpiAwarenessContextsEqual`、`GetWindowRect`、`SetCursorPos`、`GetCursorPos`、`WindowFromPoint`、`GetAncestor`、`SendInput`（呼び出しごとにMIDDLEDOWN/MIDDLEUPの組を1つ。§4.3）。

これらに加えて、managedのUIA clientとGDI+の画面取得を使う。

adapterが、汎用のWin32の入力注入（`SendInput`、`mouse_event`、`keybd_event`、clickやkey入力の代わりの `PostMessage`）を追加することはない。通常の実際のマウス・キーボード・touch・penの配送は、すべて `winapp ui` の責務である。ここで重複させると、少なくとも1つのhostで、観察できる効果なしに成功を報告することをIssue #224がすでに示した、その場しのぎの分類されていない `SendInput` の経路を、そのまま作り直すことになる。文書化した例外は3つである。

- `touch-cancel`: Windowsのtouch注入APIを、取り消される完結した接触を1つ発生させるためだけに使い、保持した接触の状態を公開することはない。
- `capture-sequence`: `click` の手順が、同じ呼び出しの中で先に解決し、画像で確認した点を、対象のWindowが最前面であることを確認した間だけclickする。
- `point-click --button middle`（§4.3）: 最前面であることを確認した対象のWindowにhit testされる点で、`SendInput` のMIDDLEDOWN/MIDDLEUPの組を1つ送る。

どの例外の `success: true` も、製品の証拠ではない。受け入れは、観察した事後条件（取得したframeとUIAの値）から得る。

## 4. UIAと実際の入力の選択

意図した挙動をテストできる場合は、常にUIA patternの操作（`invoke`、`get-value`/`set-value`、`wait-for`）を使う。nativeの `Button` のactivation、`ValuePattern` に基づく編集、待機・assertionである。実際の入力を使うのは、テスト対象の挙動がそれを必要とするときだけである。自前描画のcontrol、ポインタの経路、hover、drag/drop、splitter、ポインタのcapture、右click・context要求、キーボードの経路、または実際のkey・マウスの配送に依存するfocusの挙動である。WinUI 3の実際のkeyのE2Eは、常に `winapp ui send-keys ... --via send-input` を使う。`PostMessage` 形式のkey入力の注入が、windowlessなXAML controlの代わりとして受け入れられることはない。

ポインタのhoverは、外部の `winapp ui hover <selector> --dwell-time <ms>`（選んだ要素の中心への、実際のSendInputの移動）に委ねる。adapterの `hover --selector --dwell-ms` は、検証して転送するだけである。`winapp` が、座標へのポインタ移動の基本操作を公開せず、adapterがマウス入力を注入しないため、任意の画面座標のhoverは使えない。

マウスのdragの所要時間は、外部の `winapp ui drag --duration-ms <1..60000>` の機能に委ねる。リポジトリのadapterは、optionを検証して転送する。2つ目のマウスの経路や、ローカルの汎用のWin32の注入処理は実装しない。`--hold-ms` は移動前の静止、`--duration-ms` は単調な移動の区間、`--dwell-ms` は、離す前の、行き先での静止である。外部のJSONのフィールド `requestedDurationMs`、`actualMovementDurationMs`、`moveStepCount` が、時間の証拠になる。承認済みのupstreamのreleaseにこのoptionがない間は、Microsoft winappCli v0.6.1に基づく、固定したforkを使ってよい。nativeの証拠には、そのforkのcommit、実行ファイルのSHA-256、versionを記録する。

## 4.1 範囲を限った `touch-cancel` の例外

`touch-cancel` は、Issue #267の、nativeの取り消しの証拠のためだけに存在する。コマンドの形は次のとおり。

```text
windows-ui-driver.ps1 touch-cancel
  --hwnd <hwnd>
  --from-x <screen-physical-x> --from-y <screen-physical-y>
  [--to-x <screen-physical-x> --to-y <screen-physical-y>]
  [--hold-ms <0..2000>]
```

adapterは、行き先の座標の組が両方あるか両方ないかであることと、上限のある保持時間を検証する。使用可能な対話的な入力desktop上の、見える対象を要求し、そのHWNDを実際の最前面のWindowにする。その後、ちょうど1つの接触に対して、`CreateSyntheticPointerDevice(PT_TOUCH, 1, POINTER_FEEDBACK_NONE)` と `InjectSyntheticPointerInput` を使う。起点でDOWN、異なる行き先でUPDATE、保持の間は50 ms以下の間隔で維持のためのUPDATEのframe、最後の点で `POINTER_FLAG_CANCELED | POINTER_FLAG_UP` を発生させる。合成デバイスは、成功時も失敗時も、後始末で破棄する。旧来の `InitializeTouchInjection`/`InjectTouchInput` の経路は、新しいAPIの入口が使えない、または明示的に対応しないときだけのfallbackである。不正な新しいframeや、エラー87を隠すために使うことはない。物理的なtouchscreenは不要である。コマンドをまたぐ接触のhandle、状態ファイル、daemon、汎用のポインタ・penの注入APIはない。

成功の結果は、`hwnd`、`from`、`latest`、`hold_ms`、`sequence: "down-update-canceled"`、`injection: "windows-touch"`、および `synthetic-pointer`、または正当に選んだ `legacy-touch` のfallbackを示す `injection_backend` を含む。不正な引数は `usage_error`、不正な・なくなったHWNDは `target_error`、使えないdesktop、foreground、アクセス、または明示的に対応しないAPIの条件は `environment_blocker`、`ERROR_INVALID_PARAMETER` を含む不正なnativeのframeは、Win32のエラー付きの `tool_error` である。RDP・VMの状態や、物理的なtouchの情報がないことは、能力の条件ではない。`success: true` は注入の証拠にすぎず、製品のPASSになることはない。

## 4.2 範囲を限った `capture-sequence` の例外

`capture-sequence --hwnd <hwnd> --steps <json> --output-dir <new dir>` は、上限のある1つのJSONの手順一覧（`locate-button`、`locate-id`、`cache`、`foreground`、`click`、`sleep`、`capture`、`read`。最大200手順、50回の取得）を1つのプロセスで実行し、すべての手順にUTCと1つのstopwatchの時刻を付ける。orchestrationの設計の、animationの取得のlifecycleのための、時間の基本操作を提供する。caseの解釈、planのコンパイル、PASS/FAILの判断は行わない。

証拠の所有は、呼び出しごとである。Window、desktop、入力、ファイルシステムのどの作業よりも前に、すべての手順を検証する。各 `capture.name`（ASCIIのbasename `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$` であり、Windowsのdevice名でなく、大文字小文字を区別せずに一意であること）を含む。また、`--output-dir` が存在しないことを要求する。PNGと `sequence-result.json` は、`FileMode.CreateNew` だけで作る。既存のファイルを置き換えることはなく、`files` には、実際に書いたframeだけを載せる。

手順が失敗すると、手順全体が止まり（以降の手順、特に以降のclickは実行しない）、その添字、操作、時刻、理由を記録する。分類は§5に従う。不正な入力は `usage_error`、Windowまたは要素の欠落は `target_error`、使えないdesktopまたはforegroundは `environment_blocker`、取得、PNG、結果のJSON、または想定外のmanagedの失敗は `tool_error` である。後の保存や後始末のエラーが、最初の失敗を置き換えることはない。graphicsのオブジェクトは常に破棄し、取得したすべてのBitmapは `finally` で1回破棄し、ファイルのstreamはすべての経路で閉じる。`sequence-result.json` を書けなかったときも含めて（そのとき `success` はfalse）、コマンドはちょうど1つのJSONオブジェクトを出力する。決定的なcontractテストは、内部の `ELWINDUI_DRIVER_CONTRACT_PROBE=sequence-fault`、`sequence-names`、`sequence-init-fault` のprobeを通じて、同じ保護された経路に到達する。

対象のWindowのUIAのrootの解決も、同じ保護されたlifecycleの一部である。呼び出しが所有する出力ディレクトリが存在するようになった後に行い、nullでないrootのときだけ手順を実行する。nullのrootは `target_error` である。例外は、Windowがなくなっていれば `target_error`、そうでなければ `tool_error` である。そのような失敗も、他の結果と同じように保存し（`failure_stage: initialization`、空の `steps` と `files`、nullの `failed_step_index`/`failed_step_op`）、やはりちょうど1つのstdoutのJSONオブジェクトと終了コード1になる。

## 4.3 範囲を限った中ボタン `point-click` の例外

`winapp ui click`/`drag` は左ボタンと右ボタンだけを公開するため、Issue #353は、汎用の注入処理の代わりに、範囲を限った3つ目の例外を追加した。コマンドの形は `point-click --hwnd <hwnd> --x <screen-physical-x> --y <screen-physical-y> --button middle` である。`left`/`right` は、引き続き `winapp ui drag <p> <p> [--right]` への変更のない転送であり、それ以外の `--button` の値は `usage_error` である。

入力の前に、adapterは、`--hwnd`（`--pid` だけの場合は `usage_error`）、Int32の座標（`usage_error`）、存在し、見える、空でないWindow（`target_error`）を要求する。その後、すべての座標の処理を、呼び出し元のthread上で、per-monitor-v2のDPI awarenessの下で行う。`SetThreadDpiAwarenessContext` で確立し、`GetThreadDpiAwarenessContext` / `AreDpiAwarenessContextsEqual` で確認する。確立できない場合、コマンドは、注入せずに `environment_blocker` になる。以降のすべての経路で、以前のthreadのcontextを `finally` で復元する。capture-sequenceの、プロセス全体のDPIの呼び出しは、この例外によって変わらない。

このcontextの中で、点は、対象の `GetWindowRect` の内側になければならない（左・上は含み、右・下は含まない。外側は `usage_error`）。その後、adapterは次を順に行う。

1. 対話的な入力desktopと、`touch-cancel` と共通の、確認済みのforegroundを要求する（`environment_blocker`）。
2. activationがWindowを移動・サイズ変更することがあるため、Windowの矩形を読み直す（点がもう内側になければ `environment_blocker`）。
3. `SetCursorPos` でcursorを動かし、`GetCursorPos` がその点を報告することを要求する。
4. foregroundはマウスの行き先ではないため、注入の直前に、点が対象自身にhit testされることを要求する。`GetAncestor(WindowFromPoint(point), GA_ROOT)` が対象のHWNDと等しくなければならない。覆っている最前面のWindow、activationしないWindow、所有されたpopupのWindowは、別のrootであり、注入せずに `environment_blocker`（`hit_root` 付き）になる。対象は、まだ最前面のWindowでもなければならない。

これらの確認は、確認とOSによる入力の配送の間の隙間を狭めるが、なくすものではない。adapterは、OSの入力の経路が保証されるとは主張しない。

注入は、`MOUSEEVENTF_MIDDLEDOWN` と `MOUSEEVENTF_MIDDLEUP` を運ぶ1回の `SendInput` の呼び出しである。このため、両方が連続して挿入される。DOWNだけが挿入された場合は、後始末として、`MOUSEEVENTF_MIDDLEUP` の `SendInput` を1回送る（そのとき、成功は `up_cleanup: true` を報告する）。後始末の失敗は `sequence: "down-only"` 付きの `tool_error`、何も挿入されなかった場合は `sequence: "none"` 付きの `tool_error` であり、どちらもWin32のエラーを含む。この経路で `winapp` を呼ぶことはない。nativeの手順は、差し替え可能な操作の表を経由する。contractのprobe `middle-click-path` は、記録する偽物で実際の制御の流れを動かし、失敗したすべての前提条件が、`SendInput` の呼び出しより前に戻ること、DPIのcontextを復元すること、部分的な挿入だけが後始末の契機になることを示す。

成功の結果は、`hwnd`、`point`、`button: "middle"`、`injection: "driver-middle-click"`、`sequence: "down-up"`、`window_rect`、`hit_root` を含む。中ボタンのdrag、保持したボタンの状態、コマンドをまたぐhandle、daemonはない。`success: true` は注入の証拠にすぎない。hostの環境での自己テスト `tests/live-middle-click.ps1` は、実際のdesktopで、対象のWindow自身がちょうど1回の中ボタンの押下・解放を受け取ることと、点の上にある、activationしない最前面のoverlayが、注入なしに拒否されることを確認する。

## 5. エラーと結果の分類の境界

adapterは、エラーを4つに分類する。`tool_error`（外部toolの欠落・故障）、`environment_blocker`（host・session・セキュリティの条件。少なくとも `no_interactive_desktop`、`foreground_not_target`、整合性レベル・desktopのセキュリティによる `access_denied` 相当の失敗がここに対応する）、`target_error`（指定したWindow・要素・プロセスがなくなった、または間違っている）、`usage_error`（adapterの誤った呼び出し）である。`winapp` の終了コード `0` が示すのは、driverの操作を実行したことだけであり、アプリケーション自身の状態が変わった証拠として扱うことはない。

これは、リポジトリ全体で使う、厳密なE2Eの結果の語彙につながる（運用上の定義は [`winui3-e2e.md`](../../agents/winui3-e2e.md)）。**PASS** には、操作の配送と、アプリケーションの事後条件の観察の両方が必要である。**FAIL** は、操作が製品に届いたが、事後条件が誤っていたことを意味する。**NOT RUN** は、手順または必要な証拠を集めなかったことを意味する。**BLOCKED** は、host・tool・session・セキュリティ・foregroundの条件が、nativeの操作による製品の実行自体を妨げたことを意味する。`no_interactive_desktop` と、回復できない `foreground_not_target` は、常にBLOCKEDであり、FAILになることはない。FAILにまとめると、環境の不足を製品の欠陥と誤って伝えることになる。

直接のtouchの例外では、`ERROR_INVALID_PARAMETER`（87）は、既定で常に `tool_error` である。`SM_REMOTESESSION`、`SM_DIGITIZER`、`SM_MAXIMUMTOUCHES` から分類し直すことはない。合成ポインタの注入に、物理的なtouchscreenは不要である。`ERROR_NOT_SUPPORTED`（50）、`ERROR_CALL_NOT_IMPLEMENTED`（120）、アクセス拒否、使えない対話的なdesktop・foregroundの条件は、失敗した操作がその意味を文書化している場合、引き続き環境の阻害要因である。

## 6. foregroundと座標のモデル

実際の入力では、adapterは、正確なHWNDを解決し、対応する `winapp` の実際の入力のコマンドに操作を委ねる。`winapp` の操作が、対象のforegroundの確立を所有し、foreground・sessionの失敗を、自身のbackendの結果で報告する。別の `focus-window` の呼び出しは、必須の前提条件ではない。Windowsの、focusの奪取を防ぐ規則は、その後の `winapp` の実際の入力の経路が正常なWindowを正しく対象にできる場合でも、独立した `SetForegroundWindow` の要求を拒否することがあるためである（このdriver自身の `focus-window` が、まさにその状況で、`winapp` 自身は正しく操作できた対象に対して、確実に `BLOCKED` を報告することを観察した）。`focus-window` は、明示的な診断用またはcase固有の操作として（例えば、foregroundの挙動そのものを対象とするcase）、引き続き使えるが、既定の実際の入力の経路には含まれない。

PASSには、引き続き常に、独立に観察したアプリケーションの事後条件が必要である。注入の成功（`winapp` の終了コード0）だけでは、決して十分ではない（§5を参照）。`winapp` 自身が、`no_interactive_desktop`、`foreground_not_target`、または相当するsession・整合性レベルの失敗を報告した場合、操作は `environment_blocker` / BLOCKEDに分類する。文書化した前提条件を復元した後の、制御された再試行は最大1回である。

UIA treeにない、カスタム・自前描画の座標は、常に `window.left/top + case-local offset` である。操作の直前に、新しい `list-windows` から計算し直す。移動、サイズ変更、floating Windowの作成・閉鎖、dock・undock、モニターの遷移、DPIに影響する遷移をまたいでcacheした座標を使うことはない。

## 7. プロセスの起動とstdioの所有

driverが所有するのは、プロセスの作成と、PID・Windowの発見であり、アプリケーションのlogの受け渡しではない。

子を起動する前に、driverは、自身の標準handleの継承flagを消す（`MakeOwnStdHandlesNonInheritable`。scriptの起動時に1回呼ぶ）。これは、長時間動く起動したプロセスが、*driver自身の*、呼び出し元に面したstdoutのpipeを継承し、driver自身の終了後も、その書き込み側を開いたままにすることを防ぐ不変条件である。入れ子のプロセス呼び出しをまたいで、呼び出し元がこのdriverのstdoutを取得したときに観察した、元の失敗である。

その後、`launch` は、driverが所有するredirectしたstdin/stdout/stderrのpipeなしに、対象のアプリケーションを起動する（起動したプロセス自身の `ProcessStartInfo` に、`RedirectStandardOutput`/`RedirectStandardError`/`RedirectStandardInput` を設定することはない）。これは見落としではなく、意図したものである。redirectしたが読み出さないpipeは、OSのbufferが満杯になると子を停止させる。これは、handleの継承の対策が扱うものとは*別の*種類のdeadlockである。この方式は、設計として採用しなかった（読み出しのjob、`BeginOutputReadLine` のevent handler、`CopyToAsync` による読み出しの所有は使わない。いずれも、このdriverの開発中に試し、それぞれが、再現可能な別の停止を引き起こした）。

この2つの不変条件により、起動したアプリケーションがまだ動いているかどうかにかかわらず、このdriver自身のstdoutを取得する呼び出し元には、driverのプロセス自身が終了し次第、EOFが見える。起動したアプリケーション自身のstdout/stderrが、driverのJSONのprotocolの一部になることはない。アプリケーションのlogの取得は、明示的に `launch` の範囲外である。アプリケーションのlogが必要な、長期に維持するcaseは、driverによる暗黙の取得ではなく、case・アプリケーションの明示的なlogの仕組みを使わなければならない。この分担は、`tools/windows-ui-driver/tests/driver-contract.ps1` の決定的な回帰テストが証明する。入れ子のdriverのプロセスを起動し、それを通じて長時間動く偽の子を起動し、その子がまだ生きている間に、入れ子のdriver自身のstdoutがEOFに達することと、子自身の出力が、driverの取得したstdout/stderrに現れないことを確認する。

## 8. screenshotのmode

`capture-window` は、既定で、正確なHWNDを対象とする `winapp ui screenshot` を使う。`MenuFlyout`、popup、tooltip、dropdown、または所有するWindow自身の描画の外にある他のoverlayの証拠が必要なcaseは、`--capture-screen` の経路を明示的に要求しなければならない。記録した証拠には、実際に使ったmodeを示す。caseが、一方のmodeの結果を、他方と同等であると黙って報告することはない。

## 9. 証拠のモデル

各実行は、AppKitですでに確立した、Issue単位の不変の形を使う。`.agent-state/issues/<issue>/e2e/<head-short>/<run-id>/` であり、操作ごとの別々のstdout/stderr、リポジトリのHEADと `origin/master`、hostのOSのversion・architecture・sessionの情報、`winapp --version`、`doctor` の出力、PID・HWND・位置とサイズ、事後条件の結果、必要なscreenshotを含む。生のlogは `.agent-state` の下に残す。所有するIssueが、長期に維持する証拠を要求する場合だけ、reviewer向けの小さな結果の集合だけをcommitする。

## 10. 外部依存のlifecycle

`winapp` のversionと更新は、完全にこのリポジトリの外で管理される。このため、adapterのcontractは、固定したbinaryではなく、`winapp` の文書化されたJSON・終了コードの挙動に対して定義する。`doctor` が記録したversionが、再現性の基準点である。将来の `winapp` のversionが、このadapterが依存するコマンドを取り除く、または変更した場合は、別の自動操作のframeworkへ切り替えて黙って吸収するのではなく、この設計に対する、正確なコマンド・version・エラーとして報告する。

## 11. 対象外

ElwindUIの公開APIやWinUI3 backendの挙動は変更しない。汎用のポインタの押下・解放、penの注入、持続する接触、2つ目のUI Automationの実装は持たない。`winapp` を同梱しない。driverのためのRustのworkspace crateは作らない（これはPowerShellであり、すでにPowerShellを使うWindows hostの作業手順に合う）。この設計は、Issue #224、#226、#157を実行することも閉じることもない。それらのIssue自身の検証作業が土台にできる基盤である。

## 12. 製品のE2Eの所有の境界

Windowsのdriverが実装するのは、プラットフォームの自動操作の基本操作だけである。製品のE2Eのscenarioの定義は所有しない。長期に維持する製品のscenarioは [`tests/e2e/`](../../../tests/e2e/README.md) に置き、リポジトリのE2Eの作業手順（`docs/agents/winui3-e2e.md`）を通じてこのdriverを呼ぶ。このdriver自身の `tools/windows-ui-driver/tests/` が持つのは、決定的なadapterのcontractテスト（`driver-contract.ps1`、`fake-winapp.ps1`）だけであり、製品固有の恒久的なscenarioを持つことはない。
