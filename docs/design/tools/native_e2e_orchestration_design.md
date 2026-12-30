# native E2Eのorchestrationの設計

この文書は、native end-to-end（E2E）のorchestrationに関する、長期に維持する内部構造である。将来のrunnerが提供すべき共通の挙動を定め、プラットフォーム固有の自動操作は、リポジトリが所有するAppKitとWinUI3のdriverに残す。runnerの実装、driverのコマンド一覧の変更、公開のElwindUI contractの再定義は行わない。

共通のrunnerが存在するまで、現在の運用上の正は、引き続き [`appkit-e2e.md`](../../agents/appkit-e2e.md) と [`winui3-e2e.md`](../../agents/winui3-e2e.md) である。長期に維持する製品のcaseの定義は [`tests/e2e/`](../../../tests/e2e/README.md) に置く。プラットフォームのdriverとその自己テストは、`tools/macos-ui-driver/` と `tools/windows-ui-driver/` に残る。

## 1. 範囲と権限

共通の構造は、backendに依存しない製品のcaseに適用する。caseは、製品の挙動、準備、操作、観察可能な事後条件、必要な場合の視覚的な確認点、後始末を記述する。実行中に、backendに依存しない、コンパイル済みのplanを使い、解釈する層は、共通のrunnerだけである。runnerがbackendを選び、planの各操作を、選んだプラットフォームのdriverの基本コマンドの呼び出しへ変換する。AppKitとWinUI3のdriverは、共通のplan自体を使うことも解釈することもない。プラットフォームの自動操作の基本操作を実行し、adapter固有の仕組み、結果、エラーを正規化する。長期に維持するcaseやコンパイル済みplanのschemaを解析せず、共通のcaseの順序を決めず、共通の製品の受け入れの意味も所有しない。

これは内部のtoolingの設計である。`docs/specs/` の変更、Rust API、driverのrefactoring、providerの起動処理・設定の変更は必要としない。ここで説明する将来の機能は、文書に書かれているだけでは、使えることにはならない。

## 2. script優先の実行モデル

目標とする構造は次のとおり。

```text
durable case definition
        |
        v
deterministic case compiler
        |
        v
reusable compiled plan/script
        |
        v
shared E2E runner
        |
        +--> AppKit driver
        |
        +--> WinUI3 driver
        |
        +--> optional NEEDS_VISION checkpoint
        |
        `--> result.json + immutable run evidence
```

compilerは、長期に維持するcaseと、その宣言した依存から、決定的なplanを生成する。runnerは、そのplanを準備し、通常の決定的なcaseを、上限のあるbatchとして実行し、選んだプラットフォームのdriverから、構造化した出力を集める。基本操作ごとにAIのtesterへ制御を戻すべきではない。AIのtesterは、範囲を限った実行者かつ視覚の観察者であり、コマンドのたびにplanを組み立て直す、対話的なテスト設計者ではない。

runnerは、将来、具体的なplanまたはbatchのinterfaceを公開することがある。実装が存在するまで、driverのREADMEと運用ガイドは、架空の `batch`、`run-plan`、`capture-sequence` のコマンドを、使えるコマンドとして示してはならない。

## 3. 長期に維持するcaseと決定的なコンパイル

`tests/e2e/` の下の、backendに依存しないcaseが、正となる情報源である。将来のcase・compilerのschemaはversionを持ち、planの依存を明示しなければならない。コンパイル済みのplanは、構造を含む。順序付きの操作、宣言した待機、パラメータの源、上限のある予算、証拠の要件である。プロセス固有や画面固有の実行時の値は含まない。

概念上のplanのfingerprintは、planの構造に実質的に影響する入力から得る。

1. 正規化した、長期に維持するcaseの定義
2. caseとrunnerのschemaのversion
3. 対象のbackend
4. 宣言したplanの依存
5. プラットフォームのdriverのコマンド群・versionのfingerprint
6. planのcompilerのversion

fingerprintは、リポジトリ全体のhashであってはならない。宣言したplanの依存が変わっていない場合、リポジトリのHEADの変更だけでは、planを無効にするキーにならない。

## 4. ローカルのコンパイル済みplanのcache

コンパイル済みのplanは、再利用可能な生成物である。概念上のローカルcacheは次のとおり。

```text
.agent-state/e2e-cache/<plan-fingerprint>/
```

cacheはローカルの生成物であり、Gitの無視対象のままである。依存のfingerprintが変わっていなければ、runnerは、コンパイル済みのplanを、生成し直さずに再利用する。cacheのヒットは、planの準備の最適化であり、caseが受け入れられた証拠ではない。

新しい実行の証拠には、cacheにヒットした場合も含めて、planのfingerprintまたはhashを記録する。宣言したcase、runner、driverのコマンド群、compiler、対象のbackend、または他の宣言したplanの依存が変わると、fingerprintが変わり、planを生成し直す。

この最初の構造では、生成したplanをGitに登録しない。リポジトリで管理する成果物が必要であることを、具体的な証拠が示した後にだけ、その代替案を再検討してよい。

## 5. planの再利用と、実行時の値・結果の再利用

runnerは、3つの生存期間を分ける。

| 成果物 | 再利用の規則 |
|---|---|
| コンパイル済みのplan・script | 依存のfingerprintが変わらない間、再利用できる。 |
| 実行時の値 | 実行のたびに新しく解決する。 |
| PASS/FAILの証拠 | テストしたHEADと実行環境に結び付いた、新しい不変の証拠とする。 |

planの構造を変えずに変わりうる値は、実行のたびに取得し直す。次を含む。

- プロセスIDと `CGWindowID`/HWND
- 現在のWindowのbounds
- DPIとモニターの状態
- 実行時のAX/UIA要素のidentity
- 画面の絶対座標
- 一時ファイルと証拠のpath
- タイムスタンプ

製品を変更すると、planが構造上有効なままであっても、受け入れの再実行が必要である。planのcacheがヒットしたことを理由に、以前のPASS/FAILの証拠を再利用することはない。各実行は、テストしたcommit済みのHEAD、関係する環境、planのfingerprint、driverのidentity、新しい構造化した証拠・画像の証拠を、新しい不変の実行ディレクトリに記録する。

## 6. runner、driver、testerの責務

将来の共通のrunnerは、caseの読み込み、決定的なコンパイル、cacheの参照、パラメータの解決、上限のある実行、分類、不変の証拠の組み立てを所有する。AppKitとWinUI3のdriverは、自身のプラットフォームの基本操作と、adapter固有のエラーの詳細を所有する。driverの `success: true` が示すのは、要求したdriverの操作を実行したことだけであり、製品の事後条件を示すものではない。driverが、共通のplanから製品の受け入れの意味を推測することはない。driverの基本操作の挙動は、長期に維持するcaseや共通のplanのparserを読み込まずに、独立してcontractをテストできる状態を保つ。

将来のdriverが、複数の基本操作の要求に対応する場合、まず共通のrunnerが、コンパイル済みのplanをプラットフォーム固有の基本操作のbatchへ変換し、driverがその順序付きのbatchを実行する。この場合も、driverは、backendに依存しないcaseや、コンパイル済みのplanのschemaを解析・解釈しない。driverが所有する `run-plan <shared-plan>` の形は、driverを共通のplanの2つ目の解釈者にする場合、禁止する。cache、視覚の確認点、結果の分類、animationの順序は、引き続き共通のrunnerの関心事である。driverに属してよいのは、プラットフォーム固有の基本操作のbatchの仕組みだけである。

意味的な呼び出しのような共通の操作では、runnerが、backendに依存しない操作を読み、AppKitまたはWinUI3を選び、対応するAXまたはUIAの基本操作に対応付けてから、driverを呼び出す。driverはその基本操作を実行する。操作を解釈し直すことも、どの製品の事後条件でcaseが合格になるかを決めることもない。

testerは、caseの範囲に限った、固定の指示書または準備済みのplanを受け取る。testerは、明示的な確認点で、範囲を限った視覚の判定を行ってよい。ただし、黙ってcaseを変えること、代わりのコマンドを作り出すこと、対話的に順序を設計し直すことはしてはならない。共通のrunnerが未実装の間、現在のprovider固有のtesterの手順は、プラットフォームのガイドに残る。

## 7. パラメータの解決と視覚の確認点

パラメータの解決は、次の固定の順序に従う。

```text
case constant
-> previous structured runner/driver output
-> AX/UIA query
-> OS/window metadata
-> explicit visual parameter checkpoint
```

PID、window ID、位置とサイズ、AX/UIAの状態、値など、機械的に得られる事実を、視覚で調べ直してはならない。視覚から得た安定したパラメータを再利用してよいのは、それをコンパイル時の視覚のパラメータとして明示的に宣言し、同じplanのfingerprintに含めた場合だけである。実行時の視覚のassertionを、テスト結果としてcacheすることはない。

AIの視覚の確認点の前に、runnerは、位置とサイズを機械的に取得し、役に立つ最小の関心領域（ROI）へ切り出し、該当する場合は、安全な機械的な画像検査を行う。視覚を使うのは、信頼できる機械的な源がないパラメータ、または本質的に視覚的な受け入れ条件だけである。局所的な視覚のassertionに、Window全体のscreenshotを既定で使うことはしない。機械的な比較は、無条件にピクセル単位で一致するgolden imageを要求せず、font、renderer、OSによる違いを考慮しなければならない。

明示的な視覚の確認点は、ROI、答えるべき問い、証拠のpath、許される範囲を限った結果を特定しなければならない。曖昧な視覚の証拠は、製品の失敗ではない。

## 8. 条件、foreground、プラットフォームの境界

正しさのための待機は、上限があり、条件に基づくものとする。既存のAX/UIAの `wait-for` 形式の意味を優先する。イベントを観察できない場合はpollingを使ってよいが、条件が満たされ次第終了する。固定のsleepは正しさの仕組みではなく、全体のtimeoutを延ばすことは、不安定さへの対策ではない。

foregroundが必要なのは、配送が実際の最前面の入力に依存する操作、または対象がforegroundの挙動そのものである操作だけである。AppKitで、通常foregroundを条件としない操作は、`find`、`dump-tree`、`set-focus`、`wait-for`、`click --via ax-press`、`capture-window` である。`click --via mouse`、`point-click`、`drag`、`resize`、および最前面のアプリケーションに配送が依存する合成キーボード入力では、引き続きforegroundと入力の経路が前提条件である。`capture-window` はscreenshotの取得であり、`focus-window` が必要であると文書に書いてはならない。

WinUI3のUIA patternの操作も、同じくforegroundを必要としない。実際の入力はそれとは別であり、Windowsのdriverの入力の経路の挙動を使う。`focus-window` は、診断用またはcase固有であり、一律の条件ではない。共通のrunnerを実装するまで、これらのプラットフォーム固有の規則の運用上の正は、プラットフォームのガイドにある。

## 9. 結果の分類と後始末

runnerは、`PASS`、`FAIL`、`NOT RUN`、`BLOCKED` を、厳密な境界で使う。

- `FAIL` には、有効なtargetのidentity、意図した操作の製品への配送、必要な上限付きの事後条件の待機の完了、確定的に誤った最終的な製品の状態が必要である。視覚的な受け入れでは、必要な証拠を取得済みであり、視覚の判定が確定的でなければならない。
- `BLOCKED` は、host、tool、session、セキュリティ、権限、foregroundの条件が、製品の実行を妨げたことを意味する。製品の失敗ではない。
- `NOT RUN` は、必要な操作を実行しなかった、または証拠を集めなかったことを意味する。
- `PASS` には、driverの応答の成功だけではなく、必要な製品の事後条件または証拠が必要である。

曖昧な視覚が、製品の `FAIL` になることはない。hostの前提条件の欠落、利用できないGUI session、使えないdriverは `BLOCKED` である。省略した操作、または必要な証拠の欠落は `NOT RUN` である。異常な結果の後も、後始末は必要である。起動したアプリケーションの、上限付きの終了と、分類を説明するのに必要な、正確なstdout/stderrの保存を含む。

## 10. animationの取得のlifecycle

animationの受け入れは、上限のある1つの取得の手順を使う。

1. targetとROIを機械的に解決する。
2. 上限のある取得の手順を準備状態にする。
3. 取得が準備状態であることを確認する。
4. animationを開始する。
5. 操作の単調なタイムスタンプを記録する。
6. タイムスタンプ付きの、上限のある少数のframeを取得する。
7. 十分な場合は、機械的な検査を行う。
8. 視覚の解釈が必要なときは、視覚の分析の確認点を最大1つ使う。
9. 機械的に観察できる場合は、決定的な最終的な論理状態を別に確認する。

runnerは、animationの標本化を、次のframeのたびにtesterへ戻る、AIと1枚のscreenshotの繰り返しとして実装してはならない。WinUI 3のdriverは、これを `capture-sequence` として実装する。1回の呼び出しで、上限のあるJSONの手順一覧を実行する（ボタン・要素の解決、新しい取得画像でのボタンの確認、targetを最前面にする、click、単純なsleep、メモリ上でのWindowの取得、cacheしたUIAの読み取り）。すべての手順に、UTCと1つの単調なstopwatchの時刻を付ける。このため、コマンドごとのプロセスの起動なしに、数百ms間隔でframeを取得できる。これは、`touch-cancel` に続く、driverの2つ目の、範囲を限ったプロセス内入力の例外である。AppKitのdriverに、相当するものはまだない。

## 11. 強制可能な実行の予算

将来のrunnerは、caseごとに予算を定め、消費量を実行の証拠に記録する。予算は、少なくとも次を制限する。

- runnerとdriverの往復
- 視覚の確認点
- screenshotとanimationのframe
- 再試行

既定の再試行の方針は、制御された再試行を最大1回だけ許す。必要な前提条件、targetのidentity、位置とサイズ、期待する事前条件を復元した後に限る。「念のためもう1枚screenshotを撮る」ことは、上限のない証拠の方針として認めない。

## 12. testerのモデルとeffortの方針

必要な振り分けの方針は次のとおり。

```text
Codex tester:       gpt-6-luna, reasoning effort explicitly medium
Claude Code tester: Claude Haiku 5.5, normal/default reasoning configuration
```

親agentのreasoning effortを、Codexの子の実際のeffortとして継承してはならない。providerが情報を公開する場合、実行の証拠は、実際のtesterのモデルとreasoning effortを証明すべきである。Claude Codeは、その起動処理が、後に、継承を防ぐ明示的な設定を必要としない限り、通常・既定の設定のままとする。

これは望ましい振り分けの方針であり、現在強制しているという主張ではない。リポジトリは現在、Codexの子のeffortが明示的に固定されていることを証明しておらず、`.codex/config.toml` に、その目的の確立した設定はない。対応する子の起動の仕組みがeffortを設定または証明できない場合、それは将来の実装のためのtoolingの不足である。対応しない設定キーをここで作り出すことはしない。

## 13. 現在の状態と目標の境界

プラットフォームのdriverと、そのadapter・自己テストの責務は、現在のガイドと設計に従って実装済みである。次の共通の機能は、構造上の目標であり、現在の製品のtoolingではない。

| 機能 | 現在の状態 |
|---|---|
| AppKitとWinUI3のプラットフォームのdriver | プラットフォームのadapterとして実装済み。コマンドと設計の文書を参照。 |
| 長期に維持する共通の製品のcase | 長期に維持する共通の製品のcaseは、まだ定義していない。 |
| caseのcompilerと再利用可能なplan | 計画中。未実装。 |
| ローカルのコンパイル済みplanのcache | 計画中。未実装。 |
| batchのrunner・共通の実行 | 計画中。未実装。 |
| ROIと機械的な画像のパイプライン | 計画中。未実装。 |
| 視覚の確認点のprotocol | 構造上の目標。AIの視覚の実装があるとは主張しない。 |
| animationの取得の手順 | 計画中。`capture-sequence` は未実装。 |
| Codexの子のeffortの明示的な強制・証明 | 既知のtoolingの不足。方針は文書化したが、強制していることは証明していない。 |

## 14. 代替案と不採用の選択肢

- **AIが制御する、コマンドごとの再設計:** 往復が増え、実行が非決定的になるため不採用。代わりに、1回コンパイルし、上限のあるplanを実行する。
- **リポジトリ全体のhash:** 無関係なcommitがplanを無効にすべきではないため不採用。明示的な構造の依存を使う。
- **cacheのヒット時に以前の結果を再利用する:** 実行時のidentity、製品の状態、HEAD、証拠の環境が、planの構造と独立に変わりうるため不採用。
- **AppKitで一律にforegroundを条件とする:** 意味的なAX操作とscreenshotの取得は、実際の最前面の入力を必要としないため不採用。foregroundの条件は、実際の入力のために残す。
- **全体的なsleep、または上限のないscreenshot:** 条件に基づく待機と、強制可能な取得・再試行の予算を優先し、不採用。
- **生成したplanのGitへの登録:** 最初の構造では不採用。無視対象のローカルcacheを使う。
- **AppKit専用のorchestrationの構造:** 共通の設計が、backendに依存しないorchestrationを所有し、プラットフォームのガイドは運用上のadapterのままにすべきであるため不採用。
