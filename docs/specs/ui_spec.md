# ElwindUI UI 仕様

本仕様書は、ElwindUI が提供する標準UI型およびそれらの公開インターフェース、プロパティ、イベント、バインディング意味論を定義する規範仕様（Normative Specification）である。

---

## 1. 範囲

本書は `elwindui::ui` モジュールが公開するUI型（コントロール、レイアウト、シェイプ、ウィンドウ、メニュー、タブ等）の抽象モデルと各種プロパティ・イベントの契約を定義する。

特定platformのbackend実装や内部データ構造・codegenの詳細は本書の対象外であり、[`../design/README.md`](../design/README.md) から対象designを選ぶ。共通text propertyは [`text_style_spec.md`](text_style_spec.md) を正本とする。

---

## 2. 共通モデル

### 2.1 Rustの名前空間

ElwindUI の公開UI型は原則として以下の正準パスで公開される。

```rust
elwindui::ui::<Type>
```

本仕様書内では、可読性のために `elwindui::ui::` を省略して `Button` や `Window` のように表記する。DSL上では `use elwindui::ui::*;` により裸名で参照される。

### 2.2 UI要素の分類

標準UI型は以下のカテゴリ階層に従う。

- **`UIElement`**: 全てのビジュアル要素が共有する抽象基底モデル。
- **`NativeControl`**: ネイティブウィジェットとしてレンダリングされるコントロール群の抽象基底。
- **`Layout`**: 複数の子要素を配置・整列するレイアウトコンテナ群の抽象基底。
- **`Shape`**: 自己描画を行う図形プリミティブの抽象基底。
- **`Control`**: テンプレート合成やパディングを持つ汎用コントロール基底。
- **`ContentControl`**: 単一のコンテンツスロットを持つコントロール基底。

<a id="23-common-properties"></a>
### 2.3 共通プロパティ

`UIElement` を継承する全てのビジュアル要素は、共通して以下のレイアウト・外観・フォーカスプロパティを持つ。

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `margin` | `Option<f32>` | OneWay | 外側余白 |
| `horizontal_alignment` | `Option<HorizontalAlignment>` | OneWay | 水平方向の配置（`Left`, `Center`, `Right`, `Stretch`） |
| `vertical_alignment` | `Option<VerticalAlignment>` | OneWay | 垂直方向の配置（`Top`, `Center`, `Bottom`, `Stretch`） |
| `visibility` | `Option<Visibility>` | OneWay | 表示状態（`Visible`, `Collapsed`） |
| `width` | `Option<f32>` | OneWay | 明示的幅 |
| `height` | `Option<f32>` | OneWay | 明示的高さ |
| `min_width` | `Option<f32>` | OneWay | 最小幅 |
| `max_width` | `Option<f32>` | OneWay | 最大幅 |
| `min_height` | `Option<f32>` | OneWay | 最小高さ |
| `max_height` | `Option<f32>` | OneWay | 最大高さ |
| `hit_test_visible` | `Option<bool>` | OneWay | ヒットテスト判定の有効/無効 |
| `tab_stop` | `Option<bool>` | OneWay | Tab キーフォーカス移動の対象に含まれるか |
| `focus_order` | `Option<i32>` | OneWay | Tab キー移動時の明示的な優先度順序 |
| `accessibility_role` | `Option<AccessibilityRole>` | OneWay | 明示的な意味役割。透明要素もsemantic nodeになる |
| `accessibility_label` | `Option<String>` | OneWay | アクセシブルな名前 |
| `accessibility_value` | `Option<String>` | OneWay | アクセシブルな値 |
| `accessibility_hint` | `Option<String>` | OneWay | 操作方法の補足ヒント |
| `accessibility_identifier` | `Option<String>` | OneWay | 自動化用の安定した識別子 |
| `accessibility_hidden` | `Option<bool>` | OneWay | 要素と子孫をsemantic treeから除外するか |
| `accessibility_children` | `Option<AccessibilityChildBehavior>` | OneWay | 子孫の `Automatic` / `Ignore` / `Contain` 方針 |
| `on_accessibility_action` | `fn(AccessibilityAction)` | Direct | Coreで未処理のアクセシビリティ操作 |

`NativeControl` を継承する全ての具象コントロールは、さらに以下の共通プロパティを持つ。

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `background` | `Option<Brush>` | OneWay | 背景ブラシ |
| `tooltip` | `Option<String>` | OneWay | ツールチップテキスト |
| `font_family` | `Option<FontFamily>` | OneWay | フォントファミリー（`#[text_style]`） |
| `font_size` | `Option<f32>` | OneWay | フォントサイズ（`#[text_style]`） |
| `font_weight` | `Option<FontWeight>` | OneWay | フォントウェイト（`#[text_style]`） |
| `font_style` | `Option<FontStyle>` | OneWay | フォントスタイル（`#[text_style]`） |
| `font_stretch` | `Option<FontStretch>` | OneWay | フォントストレッチ（`#[text_style]`） |
| `character_spacing` | `Option<f32>` | OneWay | 文字間隔（`#[text_style]`） |
| `foreground` | `Option<Brush>` | OneWay | 文字色ブラシ（`#[text_style]`） |

### 2.4 contentモデル

各型は子要素の受け取り方式に応じて以下のいずれかのコンテンツモデルを持つ。

- **Leaf**: 子要素を持たない末端要素（例: `TextBlock`, `Button`）。
- **Single Content**: 単一のコンテンツスロット（`#[content(content)]`）を持つ要素（例: `ContentControl`, `ScrollView`, `Window`）。
- **Collection Content**: 複数の子要素コレクション（`#[content(children)]` または `#[content(items)]`）を持つ要素（例: `VerticalLayout`, `Grid`, `Menu`, `TabView`）。

`Control` はこの分類の汎用 collection/content slot を持たない基底である。`Layout` が
collection children を所有し、`ContentControl` が単一 content を所有する。タブや項目などを
必要とする specialized control は、自身の型付き `children`/`items`/`content` を宣言する。

### 2.5 layoutと描画の意味

ElwindUI のすべてのビジュアル要素（`UIElement`）は、**Measure（計測）**、**Arrange（配置）**、**Render（描画）** の3段階のライフサイクルに従ってレイアウト計算および描画更新を行う。

#### 1. Measure パス（サイズ計測）

- **インターフェース**: `measure(available_size: Size) -> Size`
- **目的**: 親コンテナから提示された利用可能領域（`available_size`）の制約下で、要素が希望する自然サイズ（Desired Size）を計算する。
- **制約評価と並び順**:
  1. `margin` を `available_size` から減算する。
  2. 明示的なプロパティ（`width`, `height`, `min_width`, `max_width`, `min_height`, `max_height`）によるサイズクランプを適用する。
  3. コレクション・コンテンツを持つ要素は、各子要素の `measure` を呼び出し、レイアウト規則（縦並び、横並び、グリッド等）に従って自身の Desired Size を決定する。
- template-enabledな`Control`は、レイアウトに参加する最初の`measure()`のpre-measure段階で暗黙にtemplateを適用してから`measure_override`へ進む。適用されたtemplate rootは同じmeasure passで計測される。`Collapsed`などレイアウトに参加しないmeasureはtemplateを実体化せず、後に参加状態となった次のmeasureで適用する。
- **`visibility` の影響**:
  - `Visible`: 通常通りサイズ計測を行い、レイアウト領域を占有する。
  - `Collapsed`: 計測結果を常に Desired Size `(0, 0)` とみなし、レイアウト計算から完全に除外される。
- **無制約計測（Unconstrained Measure）**:
  - `ScrollView` などのスクロール可能軸では、利用可能サイズとして `f32::INFINITY`（無制約）を子要素へ渡し、コンテンツ本来の自然サイズへ成長させる。

#### 2. Arrange パス（絶対配置）

- **インターフェース**: `arrange(final_rect: Rect)`
- **目的**: 親コンテナが決定した最終的な確定領域（`final_rect`）を基に、要素自身の配置位置（Offset）と最終サイズ（Render Size）を確定し、必要に応じて子要素へサブ領域を割り当てる。
- **整列（Alignment）の適用**:
  - `horizontal_alignment` (`Left`, `Center`, `Right`, `Stretch`) および `vertical_alignment` (`Top`, `Center`, `Bottom`, `Stretch`) を評価し、`final_rect` 内での配置座標を確定する。
  - `margin` によるオフセットを最終位置へ加算する。
  - 明示的な `width` / `height` は要素自身の配置サイズを制約するが、親から渡された `final_rect` は縮めない。各軸の alignment はその矩形内で要素を配置するため、明示サイズと `Center` / `Right` / `Bottom` を組み合わせても余白に合わせて位置が決まる。明示サイズと `Stretch` を同じ軸に指定した場合、要素は明示サイズを保ち、先頭側 (`Left` / `Top`) に配置される。

#### 3. Render パス（描画出力）

- **目的**: Arrange パスで確定した領域情報に従い、画面へビジュアル要素を出力する。
- `Shape`や`TextBlock`等の自前描画要素と`NativeControl`は、同じarranged bounds、visibility、clip、opacity semanticsに従って出力される。

#### 4. レイアウトの無効化（Layout Invalidation）

見た目やサイズに影響を与えるproperty（`width`, `height`, `margin`, `text`, `visibility` 等）が更新された場合、必要なMeasure/Arrange/Renderが次のUI更新で再実行される。同じ更新中の複数変更はobservableな中間layoutを公開せずcoalesceしてよい。

各要素はMeasure/Arrangeの結果が有効かどうかを保持する。有効な要素に対し、前回と同じ`available`（Measure）または同じ`final_rect`（Arrange）で再度呼び出した場合、`measure_override`/`arrange_override`は実行されず、前回の結果がそのまま使われる。無効化は祖先へ伝わり、次のlayoutでは無効化された経路だけが再計算される。

このため、`measure_override`/`arrange_override`を上書きする要素は、自身の結果を左右する入力が変わったときに、その要素の`invalidate_measure()`（DesiredSizeに影響する場合）または`invalidate_arrange()`（配置のみに影響する場合）を呼ばなければならない。対象となる入力は、無効化を伴う組み込みpropertyや子要素のDesiredSize以外のもの（独自の状態、外部データ、子孫要素の測定結果など）である。`invalidate()`は、Arrangeだけを無効化する。親のMeasureは子要素のDesiredSizeだけに依存し、孫以下の測定結果を読んではならない。また、未完了のMeasureはArrangeの前に実行される。1回のレイアウト更新では、途中で発生した無効化が解消するまで（上限あり）Measure/Arrangeを繰り返す。

### 2.6 イベントルーティングのモデル

ElwindUI のイベント伝播はルーティングイベントモデルを採用している。`#[routed]` が指定されたイベントは、単一要素内にとどまらず視覚ツリー（Visual Tree）に沿って伝播する。

#### 1. Routing Strategies（ルーティング戦略）

イベントの種類に応じて以下の2つのルーティング戦略が用いられる。

1. **Bubbling（バブリング / 下から上へ）**:
   - イベント発生源（Target）のノードから開始し、`visual_parent` チェーンを辿ってルート要素（Window/Root）に向けて親方向へ順次伝播する。
   - 主な対象: マウス/ポインタイベント（`on_pointer_pressed`, `on_pointer_released`, `on_pointer_moved`, `on_pointer_canceled`, `on_pointer_wheel_changed`, `on_tapped`, `on_double_tapped`, `on_right_tapped`）、キーボード入力（`on_key_down`, `on_key_up`, `on_text_input`）。
2. **Direct（ダイレクト / ルーティングなし）**:
   - ツリー伝播を行わず、イベントが発生した特定の要素のハンドラのみを直接呼び出す。
   - 主な対象: 領域進入/退出（`on_pointer_entered`, `on_pointer_exited`）、フォーカス変化（`on_got_focus`, `on_lost_focus`）、コントロール固有の状態変化通知（`TabView::on_select` 等）。

#### 2. イベント処理とhandledフラグ

ルーティングイベントは引数として `RoutedEventArgs` を受け取る。
- **`handled` フラグ**: いずれかのハンドラが `args.set_handled(true)` を呼び出すと、その時点で上位ノードへのイベント伝播が打ち切られる。
- **処理済みイベントも受け取るハンドラ**: `register_routed_handler_handled_too` で登録したハンドラは、下位のハンドラが `handled` を設定した後も呼ばれる。通常のハンドラは処理済みのイベントでは呼ばれず、伝播はこの種類のハンドラに届くためだけに続く。
- コントロールが固有の標準動作（例: `Button` が Enter キーでクリックを発火する処理）を完了した場合、通常 `handled = true` を設定して親要素への重複伝播を防止する。

#### 3. 入力の配送とhit testing

- **ポインタイベント**:
  - host-root-relative論理座標を基に視覚ツリーを検索（`hit_test`）し、クリッピング、表示状態（`visibility`）、ヒットテスト有効性（`hit_test_visible`）を考慮して最前面のターゲット要素を決定した後、Bubbling/Direct ルーティングを開始する。
  - press中は暗黙captureを維持し、pointerが元要素またはhost boundsの外へ移動しても`moved`/`released`をpress targetへ配送する。hoverの`entered`/`exited`判定は実cursor位置を使い続ける。
  - native cancellation、capture loss、host/subtree teardown等で正常なreleaseが成立しない場合は、capture状態とtap/double-tap候補を先に破棄し、press targetへ`on_pointer_canceled`を一度だけBubbling配送する。payloadは最後に観測したroot/screen位置とmodifierを保持し、`button`は`None`とする。以後のmoveは新たにhit testする。
- **キーボードイベント**:
  - 現在のフォーカス要素をターゲットとして決定した後、Bubbling ルーティングを開始する。

### 2.7 focus管理とキーボード操作

ElwindUI は、キーボード入力およびアクセシビリティ操作のためのフォーカス管理モデルを提供する。

#### 1. focusのモデルと範囲

- **フォーカスモデル**: 各ウィンドウ/ルートコンテナは、ツリー内で現在アクティブな単一のキーボードフォーカス保持要素を追跡・管理する。
- **フォーカス移動**: マウスクリック、Tabキー操作、またはプログラムによる `focus()` 呼び出しによってフォーカスが切り替わる。

#### 2. focusイベント

フォーカス状態の変化に伴い、以下のルーティングイベントが発火する。

| イベント名 | シグネチャ | 方式 | 説明 |
|---|---|---|---|
| `on_got_focus` | `fn()` | Direct | 要素がフォーカスを獲得した際に発火 |
| `on_lost_focus` | `fn()` | Direct | 要素からフォーカスが離脱した際に発火 |

#### 3. キーボード移動の意味

- **Tab / Shift+Tab 遷移**:
  - `focus_order` の昇順に従ってフォーカスを移動する。`focus_order` が同値の場合は視覚ツリーの先順位（Pre-order traversal）に従う。`tab_stop: false` の要素はスキップされる。
  - `TabView` の選択中のページと `ScrollView` の `content`（入れ子コンテンツ）も、同じ Window の Tab 順に含まれる。入れ子コンテンツの tab stop は、所有するコントロールの直後に、一続きのまとまりとして並ぶ。所有するコントロールが tab stop でない場合も、その位置に並ぶ。入れ子の中の入れ子にも同じ規則を適用する。
  - `focus_order` は、同じ入れ子コンテンツの中（入れ子の外側では、入れ子コンテンツを除いた Window の中）だけで比較する。入れ子コンテンツの中の値は、外側の順序に影響しない。所有するコントロールの `focus_order` は、まとまり全体の位置を決める。
  - 端では Window 全体の反対側の端へ戻る。入れ子コンテンツの端では戻らず、外側の次（または前）の tab stop へ移る。
  - 選択されていないページと、`Collapsed` のコントロールが所有する入れ子コンテンツは、Tab 順に含まれず、`focus()` でもフォーカスを受け取らない。
  - 移動先が `ScrollView` の表示範囲に収まっていない場合、移動先が見える位置まで、必要な分だけスクロールする。`ScrollView` が入れ子の場合は、外側もスクロールする。移動先が表示範囲より大きい場合は、上端・左端を見せる。すでに全体が見えている場合と、スクロールが無効な軸では、位置を変えない。`focus()` によるフォーカス移動は、このスクロールの対象に含めない。
- **フォーカスの一意性**: 入れ子コンテンツを含む 1 つの Window の中で、フォーカスを保持する要素は常に 1 つ以下である。別の要素へ移るときは、移動元の `on_lost_focus`、移動先の `on_got_focus` の順に 1 回ずつ発火する。`on_lost_focus` のハンドラーが別の要素へフォーカスを移した場合は、その新しい要求を優先し、元の移動は行わない。
- **デフォルトボタン（Default Accelerator）**:
  - 単一ラインテキストボックス（`TextBox`）等の入力中に Enter キーが押下された場合、現在のウィンドウ内で `is_default: true` が指定された `Button` のクリックイベントを自動発火する。

---

## 3. 基底型

### `UIElement`

全てのビジュアル要素の抽象基底カテゴリ。

#### UIElementの共通イベント

| イベント名 | シグネチャ | 方式 | 説明 |
|---|---|---|---|
| `on_key_down` | `fn(KeyEventArgs)` | Bubbling | フォーカス保持中に物理キーが押下された際に発火 |
| `on_key_up` | `fn(KeyEventArgs)` | Bubbling | フォーカス保持中に物理キーが離された際に発火 |
| `on_text_input` | `fn(TextInputEventArgs)` | Bubbling | 文字列テキスト入力が行われた際に発火 |
| `on_got_focus` | `fn()` | Direct | 要素がフォーカスを獲得した際に発火 |
| `on_lost_focus` | `fn()` | Direct | 要素からフォーカスが脱落した際に発火 |
| `on_pointer_pressed` | `fn(PointerEventArgs)` | Bubbling | ポインタが要素上で押下された際に発火 |
| `on_pointer_released` | `fn(PointerEventArgs)` | Bubbling | ポインタが要素上で離された際に発火 |
| `on_pointer_moved` | `fn(PointerEventArgs)` | Bubbling | ポインタが要素上で移動した際に発火 |
| `on_pointer_canceled` | `fn(PointerEventArgs)` | Bubbling | 暗黙capture中の操作が正常なreleaseなしで中止された際に一度だけ発火 |
| `on_pointer_entered` | `fn(PointerEventArgs)` | Direct | ポインタが要素領域内に進入した際に発火 |
| `on_pointer_exited` | `fn(PointerEventArgs)` | Direct | ポインタが要素領域外へ退出した際に発火 |
| `on_pointer_wheel_changed` | `fn(PointerWheelEventArgs)` | Bubbling | マウスホイール操作時に発火。`delta_x`/`delta_y` は内容を動かす量（論理ピクセル、正で右/下）。スクロールしたハンドラは `handled` を設定し、その場合だけ外側の native スクロールへは渡らない |
| `on_tapped` | `fn(TappedEventArgs)` | Bubbling | タップ/クリック操作時に発火 |
| `on_double_tapped` | `fn(TappedEventArgs)` | Bubbling | ダブルタップ操作時に発火 |

`PointerEventArgs.position`は常にhost root左上を原点とするY-down論理座標であり、bubble先要素相対ではない。`screen_position: Option<Point>`は同じnative eventの位置をprimary desktop左上基準のY-down論理座標へ正規化した値である。backendがnative変換を提供できない場合は`None`とし、Windowの外形位置やtitlebar寸法から推定してはならない。

`CoordinateHost`はhosted treeに同じ座標変換を提供する。

```rust
pub trait CoordinateHost {
    fn root_to_screen(&self, point: Point) -> Option<Point>;
    fn screen_to_root(&self, point: Point) -> Option<Point>;
}
```

両方向とも論理座標を受け取り、native変換に失敗した場合は`None`を返す。
#### UIElementの共通プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `margin` | `Option<f32>` | OneWay | 外側余白 |
| `horizontal_alignment` | `Option<HorizontalAlignment>` | OneWay | 水平配置（Stretch, Left, Center, Right） |
| `vertical_alignment` | `Option<VerticalAlignment>` | OneWay | 垂直配置（Stretch, Top, Center, Bottom） |
| `visibility` | `Option<Visibility>` | OneWay | 表示状態（Visible, Collapsed） |
| `hit_test_visible` | `Option<bool>` | OneWay | ヒットテスト対象か否か（既定値: `true`） |
| `tab_stop` | `Option<bool>` | OneWay | キーボードフォーカス遷移（Tabキー）の対象か否か |
| `focus_order` | `Option<i32>` | OneWay | キーボードフォーカス移動の優先順位 |
| `width` | `Option<f32>` | OneWay | 明示的な幅 |
| `height` | `Option<f32>` | OneWay | 明示的な高さ |
| `min_width` | `Option<f32>` | OneWay | 最小幅 |
| `min_height` | `Option<f32>` | OneWay | 最小高さ |
| `max_width` | `Option<f32>` | OneWay | 最大幅 |
| `max_height` | `Option<f32>` | OneWay | 最大高さ |
| `context_menu` | `Option<Menu>` | OneWay | 要素またはその子孫に対する標準コンテキストメニュー（既定値: `None`） |
| `context_menu_presentation` | `ContextMenuPresentation` | OneWay | コンテキストメニューの表示方式（`Native` / `Custom`, 既定値: `Native`） |
| `context_popup` | `Option<ViewFactory>` | OneWay | 任意のUIElementツリーを内容とするCustom Context Popup（既定値: `None`）。`ViewFactory` は popup 専用ではない汎用の deferred View factory型 — 詳細は `docs/design/runtime/view_factory_design.md` |
| `context_popup_backdrop` | `SurfaceBackdrop` | OneWay | この要素が所有する `context_popup` および `context_menu`（`ContextMenuPresentation::Custom`）の `PopupSurface` 背景外観（既定値: `SurfaceBackdrop::System`） |

#### context requestと検索の意味

- **context request**:
  - コンテキストメニュー/ポップアップの表示要求は、プラットフォーム標準のコンテキスト操作（pointer-based platform context request、platform-standard keyboard context request、アクセシビリティ操作等）によって発生する。
  - Core は具体的な物理入力（右ボタン、Shift+F10、Ctrl+Click等）に依存せず、プラットフォーム中立な `ContextRequest` セマンティクスを扱う。
  - 既存の `on_right_tapped` は低レベルなポインタジェスチャイベントとして独立して維持され、コンテキストメニューの有無によって抑止・置換されない。
- **祖先の検索**:
  - イベント対象の要素自身に `context_menu` / `context_popup` が指定されていない場合、視覚ツリー（Visual Tree）の親要素（`visual_parent`）をルート方向へ探索し、**最も近い祖先（nearest ancestor）** に設定された定義を採用する。
- **排他制約**:
  - 同一の要素に対して `context_menu` と `context_popup` を同時に指定することは禁止され、DSL コンパイル時エラーとなる。
- **表示**:
  - `ContextMenuPresentation::Native`: プラットフォーム固有のネイティブメニュー（macOS: `NSMenu`, Windows: `MenuFlyout`）を用いて表示する。
  - `ContextMenuPresentation::Custom`: 標準 `Menu` セマンティックモデルを ElwindUI の自前描画で `PopupSurface` 上に表示する。メニューの背景には `PopupSurface` の `SurfaceBackdrop` が見え、有効項目の文字・アイコン色は実効外観（`platform_prefers_dark()`）に応じてライト/ダーク適応し、無効項目は中間グレー、ホバー行はハイライト背景＋高コントラスト文字で描画する。
  - `context_popup` は常に Custom Render（`PopupSurface`）として表示される。
  - `PopupSurface` の背景外観は、解決された所有要素（`UIElement` の `context_popup_backdrop`、または `TrayIcon` の `popup_backdrop`）の `SurfaceBackdrop`（既定値: `SurfaceBackdrop::System`）に従う。

#### PopupSurfaceとライフサイクル

- **PopupSurface**:
  - プラットフォームの独立ポップアップサーフェス（ウィンドウ/パネル）を利用し、owner Window の境界を越えて表示可能。
  - owner Window より前面かつ `NativeControl` よりも前面の Z-order を維持する（application-global な最前面にはしない）。
  - モニターの有効表示領域（work area）内に収まるよう、右/下の端部では自動的に左/上方向へ反転（flip）配置される。
  - flip / work area への収め込みは、ポップアップが実際に表示する内容サイズに対して行う。ネイティブ子要素が表示後に初めて自然サイズを報告するバックエンドでは、そのサイズで配置を再計算し、内容を切り詰めない。
- **Dismiss と置換**:
  - light-dismiss の popup または context menu の表示中に、主ボタン（左クリック）で外側をクリックした場合は閉じるだけで、そのクリックは下の要素に届かない。
  - 表示中に二次ボタン（右クリック）で別の場所をクリックした場合は、表示中のものを閉じたうえで、同じクリックでその位置の context request を処理する（その位置にコンテキストメニュー/ popup があれば開く）。もう一度クリックし直す必要はない（Win32・macOS の一般的な挙動）。
  - その context request の対象は、クリック位置で実際に入力を受ける要素で決まる。開いていた popup のホストと同じである必要はなく、同じ Window 内で同時に表示されている別のコンテンツホスト（例: 隣の `ScrollView` の内容、`TabView` のタブ内容）上でも同じ 1 回のクリックで置換される。非表示（選択されていないタブ等）・削除済み・破棄済みのホスト、Window の外、主ボタン・Escape・フォーカス喪失による dismiss では新しいメニューを開かない。
- **入れ子コンテンツの破棄**: ネイティブコントロールが保持する入れ子コンテンツ（`TabView` の各タブの内容、`ScrollView` の `content`）を、コントロール自体は残したまま個別に削除・差し替えた場合（タブの削除・`clear`、`content` の再設定）、そのコンテンツから開いた popup を先に閉じ、次にコンテンツを一度だけ unmount し、論理親との関係を解除し、その後でネイティブ側の切り離し（ネイティブ子要素・タブ項目の除去）を行ってから新しいコンテンツを取り付ける。コンテンツの unmount 中（取り付けられなかった内容の unmount 中を含む）に同じコントロールへ別の内容が設定された場合は、すべての破棄が終わってから最も新しい要求の内容だけが取り付けられ、それより前の要求の内容は取り付けられずに一度だけ unmount される（同じ内容が再度要求された場合、その内容は unmount しない）。既に unmount された内容は二度と取り付けない。最新の要求が既に unmount された内容を指す場合、その要求は無効として扱い、入れ子コンテンツは空になる（それ以前の要求の内容もすべて破棄済みのため、代わりに採用するものはない）。待機中の変更がない状態で破棄済みの内容が設定された場合は無視し、現在の内容を維持する。同じ UIElement インスタンスを複数の所有者が同時に保持することはない。所有は入れ子コンテンツの単位で判定し、同じコントロールの別の入れ子コンテンツ（例: 同じ `TabView` の別のタブ）も別の所有者として扱う。たとえば同じインスタンスを 2 つのタブの `content` に設定した場合、先に取り付けたタブだけがそれを保持し、もう一方のタブの内容は空になる。別の生きた所有者（他のコントロール・コンテナ）がすでに論理親になっている内容を要求した場合、その要求は拒否され、元の所有者の保持は変更されず、その内容は unmount もされない（待機中の変更がない状態なら現在の内容を維持し、変更の途中で最新の要求が拒否された場合は入れ子コンテンツは空になる）。コントロール自体が unmount された・タブとして削除された後は、その入れ子コンテンツに内容を設定しても取り付けられず、その内容は一度だけ unmount される。コントロールや Window 全体の破棄時に、既に破棄したコンテンツを再度 unmount してはならない。
- **ライフサイクルとEnvironment**:
  - `context_popup` の内容は、popup が開かれるたびに新たに構築（build）される。owner Component の mount 時点では構築されない。
  - `ViewFactory` は owner を延命しない。owner が既に解放されている場合、内容は構築されず、popup は表示されない。
  - **宣言的 DSL と低レベル API**: `context_popup: view! { .. }`（`view!` と同じ文法）では、owner Component の bare な識別子参照が自動的に現在値を読む。名前解決とライブ更新の規則は [`dsl_spec.md`](dsl_spec.md) §4 を参照。低レベル API の `ViewFactory::new(|ctx| ...)` も利用できるが、この場合に現在値を読むかどうかは、クロージャが `ctx.owner`/`ctx.environment` から値を読むかどうかで決まる。
  - 内容の `EnvironmentContext` は、ターゲット要素の有効な Environment から `derive()` された popup 専用の派生コンテキストであり、ターゲット要素自身の Environment を変更しない。この派生コンテキストには、popup を閉じるための `PopupDismissAction` が設定され、内容から `#[environment(popup_dismiss)]` で取得できる。
  - **表示前の dismiss**: 内容の構築中（`on_mount` を含む）に `PopupDismissAction::dismiss()` が呼ばれた場合、popup は一切表示されず（表示してから閉じる動作にはしない）、構築済みの内容は unmount される。
  - **表示の失敗**: ネイティブ側で popup を表示できなかった場合、構築済みの内容は unmount され、何も表示されない。
  - **Close 時の解放**: どの経路で閉じても、内容は子から先に、ちょうど 1 回だけ unmount される（`on_unmount`・購読解除を含む）。閉じた後に `PopupSurfaceHandle` を保持し続けても、内容は解放される。
    - ElwindUI が閉じる経路（`PopupDismissAction`、項目選択、別の popup への置換、`PopupSurfaceHandle::close()`、ハンドルの破棄）では、`on_unmount` はネイティブ popup が非表示になる前に実行される。
    - バックエンドが「閉じた後」にしか通知しない経路（WinUI 3 のネイティブ light-dismiss）では、`on_unmount` の時点でネイティブ popup が既に非表示の場合がある。`on_unmount` からネイティブ popup がまだ見えていることを前提にしてはならない。
  - 内部の処理順とバックエンドごとの方式は [`popup_context_menu_design.md`](../design/runtime/popup_context_menu_design.md) と [`view_factory_design.md`](../design/runtime/view_factory_design.md) を参照。

### `NativeControl`

ネイティブプラットフォームのウィジェットと接続される要素の基底カテゴリ。

### `Layout`

子要素のサイズ計測（Measure）および配置（Arrange）を統括するレイアウトコンテナの基底カテゴリ。

### `Shape`

ベクター図形を描画する要素の基底カテゴリ。[Graphics Specification](graphics_spec.md) で定義される描画型を参照する。

#### Shapeの共通プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `fill` | `Option<Brush>` | OneWay | 塗りつぶしブラシ |
| `stroke` | `Option<Brush>` | OneWay | 輪郭線ブラシ |
| `stroke_width` | `Option<f32>` | OneWay | 輪郭線の太さ |

### `Control`

スタイリング、テーマ設定、テンプレート合成に対応した汎用コントロール基底。
typed factoryと選択規則は[ControlTemplate Specification](control_template_spec.md)で定義する。templateを持つ派生型では、最初のtemplate適用までtemplate rootが存在しないことがある（mount完了時点を含む）。適用されたtemplateの単一rootはVisual childになるが、logical childにはならない。
`UIElement::apply_template() -> bool`はtemplateを持たない要素では`false`を返す。`#[overridable] fn on_apply_template(&self)`はroot接続後に一度だけ呼ばれる。
`Control` 自身は公開 content collection を持たない。templateのuse-siteで書かれたbare childは
templateとは独立して、effective `#[content(...)]`が指定するフィールドへ入る。collection childrenは`Layout`、
単一のlogical contentは`ContentControl`、専用の複数項目は各specialized controlが所有する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `padding` | `Option<f32>` | OneWay | 内側余白 |

### `ContentControl`

`Control` を継承し、単一のコンテンツプロパティを提供する基底。
raw `ContentControl`は従来どおりcontentをdirect Visual childとして表示する。template-enabled派生型では
contentのlogical parentを`ContentControl`に保ったまま、template内の`ContentPresenter`だけがVisual配置する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `content` | `UIElement` | OneWay | 保持する単一の子要素 |

### `ContentPresenter`

templated parentのlogical contentを自身の単一Visual childとして表示するbackend非依存Control。
logical parentは書き換えず、`set_content`による置換へ追従する。通常のapplication treeで独立した
content containerとして使うためのControlではない。

### `elwindui_custom_controls::CustomTabView`

Docking が共有する backend-neutral な templated tab control。通常の
application control と同じ `#[component]` authoring で提供され、標準の
`Grid`/`HorizontalLayout`/`TextBlock`/`IconSourceElement`/`Rectangle` を
使う authored `template: template_view! { ... }` が既定の visual subtree になる。native
`TabView` の wrapper でも、`RenderContext` で chrome を直接描く control
でもない。

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `children` | ordered `CustomTabViewItem` list | OneWay/content | tab item の順序付き collection |
| `selected_index` | `usize` | TwoWay | 選択中の index。source setter は echo せず、範囲外値は保持する |
| `tab_strip_position` | `TabStripPosition` | OneWay | `Top` / `Bottom`、既定値 `Top` |
| `close_button_presentation` | `CloseButtonPresentation` | OneWay | `Always` / `OnPointerOver` / `Never`、既定値 `Always` |
| `show_add_button` | `bool` | OneWay | 最後のタブの後に追加ボタンを表示するか。既定値 `false` |
| `add_button_label` | `String` | OneWay | 追加ボタンのアクセシビリティ名。既定値 `"Add tab"`。アプリが翻訳済みの文字列を渡す |
| `on_add_request` | `fn()` | — | 追加ボタンの操作で 1 回通知する。子リスト・選択は変更しない |
| `on_close_request` | `fn(usize)` | — | closable な項目のクローズ要求を index で通知する。項目は削除しない |

`CustomTabViewItem` は `ContentControl` を継承し、`header: String`、
`icon: Option<IconSource>`、`closable: bool`（既定値 `true`）を持つ。
`content` は inherited single-content slot のままである。icon は
`IconSourceElement` で realization し、user image を recolor しない。
item の authored visual subtree は tab header（header `TextBlock`、optional
icon、fixed close slot、selected indicator）であり、logical `content` は
item の header ではなく `CustomTabView` の内容領域に表示する。

`CustomTabView` の close request・add request は通知だけであり、item を自動で追加・削除せず、
選択も変更しない。Native `TabView` と異なり、ドキュメントのように追加・クローズが必要なタブはこちらを使う。
`closable == false` または `Never` の close target は request を発生させない。
tab drag は左ボタンの移動が 4 logical px に達してから開始し、開始・移動・
完了 payload は root-relative position と optional `screen_position` を保持する。
Core cancellation は active drag を `canceled = true` で一度だけ完了させる。

### `elwindui_custom_controls::CustomGridSplitter`

`Control` を継承する backend-neutral な templated splitter。親の
`Grid` と attached row/column を解決し、Grid の track definitions を
baseline-derived に変更する。既定 template は six-by-six の `Rectangle` で、
通常の Grid/alignment によって長軸へ stretch される。

`resize_direction`（`Auto` / `Columns` / `Rows`）、`resize_behavior`、
`parent_level`、`drag_increment`、`keyboard_increment` を持ち、pointer と
keyboard は同じ制約付き resize engine を使う。通知は Grid mutation または
rollback の後に `GridSplitterResize*EventArgs` として発行される。

---

## 4. Window

### `elwindui::ui::SurfaceBackdrop`

`Window` および `PopupSurface`（`TrayIcon.popup`、`UIElement.context_popup`、`ContextMenuPresentation::Custom`）のネイティブ背景マテリアル / 透過外観を指定する列挙型。

```rust
pub enum SurfaceBackdrop {
    System,      // 既定値: OS・サーフェス種別に応じた標準の半透明外観
    Glass,       // macOS 26+ Liquid Glass（非対応環境では Translucent 相当へフォールバック）
    Translucent, // すりガラス / Vibrancy / Desktop Acrylic 等の半透明マテリアル
    Solid,       // 不透明な単色システム背景（ブラー・透過なし）
    Transparent, // ブラーなしの完全アルファ透過（未描画・透明pixel越しに背後を表示）
}
```

- `SurfaceBackdrop::System`（既定値）:
  - macOS 26+ (AppKit): Liquid Glass（`NSGlassEffectView`）。
  - macOS 26 未満 (AppKit): すりガラス（`NSVisualEffectView`、`Window` は `UnderWindowBackground`、`PopupSurface` は `Popover`）。
  - Windows (WinUI 3): `Window` は `MicaBackdrop`、`PopupSurface` は `DesktopAcrylicBackdrop` 相当の半透明サーフェス（OS 非対応・生成失敗時は安全にフォールバック）。
- `SurfaceBackdrop::Glass`: macOS 26+ で Liquid Glass を明示指定する。旧 macOS や非対応バックエンドでは `Translucent` 相当へ安全にフォールバックする。
- `SurfaceBackdrop::Translucent`: ブラーを伴う半透明マテリアル（macOS: `NSVisualEffectView`、WinUI 3: `DesktopAcrylicBackdrop` / 半透明サーフェス）。
- `SurfaceBackdrop::Solid`: 不透明なシステム単色背景（ブラー・透過なし）。
- `SurfaceBackdrop::Transparent`: ブラーなしの完全アルファ透過（従来の `Window.transparent: true` と同等）。
- ボーダーレスな `PopupSurface`（AppKit）では `System` / `Glass` / `Translucent` / `Solid` で四隅の角丸とシャドウを適用し、`Transparent` では矩形シャドウを無効化する。

<a id="window"></a>

### `elwindui::ui::Window`

アプリケーションの最上位領域を表すトップレベルウィンドウ。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `title` | `String` | OneWay | ウィンドウタイトル |
| `menu_bar` | `Option<MenuBar>` | OneWay | ウィンドウのメニューバー。既定値 `None`。`None` を設定すると外れる。DSLでの書き方は[DSLでの設定](#menu-bar-in-dsl)を参照。表示中に変更してもウィンドウの内容は変わらない。表示される場所は[表示されるメニューバー](#displayed-menu-bar)を参照 |
| `content` | `UIElement` | OneWay | ウィンドウのメインコンテンツ |
| `theme` | `Option<ThemeHandle>` | OneWay | ウィンドウ固有のテーマ設定 |
| `backdrop` | `SurfaceBackdrop` | OneWay | ウィンドウの背景外観（マテリアル・透過種別）。既定値は `SurfaceBackdrop::System`。window decoration は変更しない |
| `transparent` | `bool` | OneWay | 後方互換プロパティ。`true` では client 領域の alpha を保持し、ブラーなしで背後の window を表示する（`SurfaceBackdrop::Transparent` 相当）。既定値は `false`。window decoration は変更しない |
| `always_on_top` | `bool` | OneWay | `true` では通常windowより上のplatform topmost/floating levelを使い、`false` では通常levelへ戻す。既定値は`false` |
| `left` | `Option<f32>` | OneTime | 初期X座標 |
| `top` | `Option<f32>` | OneTime | 初期Y座標 |
| `width` | `Option<f32>` | OneTime | 初期幅 |
| `height` | `Option<f32>` | OneTime | 初期高さ |

#### 例

```rust
Window {
    title: "ElwindUI Application"
    backdrop: SurfaceBackdrop::System
    always_on_top: false
    width: 800.0
    height: 600.0
    content: VerticalLayout {
        TextBlock { text: "Hello, ElwindUI!" }
    }
}
```

`backdrop`、`transparent`、`always_on_top` は初回 `show()` の前でも表示中でも setter により変更できる。`transparent: true` を設定すると実効バックドロップは `SurfaceBackdrop::Transparent` となり、`transparent: false` へ戻すと `backdrop` が `Transparent` だった場合は既定の `SurfaceBackdrop::System` へ戻る（それ以外の明示 `backdrop` が保持されている場合はそれを復元する）。`set_backdrop(value)` は `backdrop` を更新し、同時に `transparent` を `value == SurfaceBackdrop::Transparent` へ同期する（後勝ち）。透過・半透明は click-through、frameless 化、任意 content からの window drag を含まない。

#### ライフサイクル（#80、`docs/design/runtime/component_lifecycle_design.md` §4g）

`#[elwindui::component(inherits Window)]` で宣言したcomponent（host合成）は、最初はmountされていない。`let window = MyWindow::new(..);` は、論理instanceとnative windowの外枠を作るが、`view!` の本体を評価せず、contentの木も構築しない。

- `show()`: mountされていないinstanceへの最初の呼び出しでは、このWindowの有効なEnvironment（application Environment、`elwindui::core::environment::application_environment()` から派生）を確立し、最初の `view!` の構築をちょうど1回行い、その後native windowを表示する。`new()` と最初の `show()` の間に設定したプロパティ（例: `set_title`）は、この最初の構築に反映される。mount済みで非表示のウィンドウを再び表示しても、再mountや再構築は行わない。
- `hide()`: 表示状態だけを変える。mount済みのcontentの木、Environmentの購読、componentの状態はすべて維持される。続く `show()` は、再mountや再構築なしにウィンドウを再び表示する。
- `close()`: mountの寿命を終える。最初に、このWindow自身の表示中のcustom popup・context menuがあれば閉じる（その内容は `on_unmount` を含めてunmountされる）。次にWindowのcontentの部分木をunmountし、続いてWindow component自身の `on_unmount` を実行してプロパティとEnvironmentの購読を解除し、`menu_bar` を外し、最後にnative Windowをちょうど1回閉じる。繰り返しの `close()` は何もしない。閉じた `Window` に `menu_bar` を設定しても何も起きず、その `MenuBar` は他の場所で使える。
- **nativeのクローズ**: nativeの操作（タイトルバーの閉じるボタン）でウィンドウを閉じると、同じ `close()` のlifecycleが動く。このため、nativeのクローズとプログラムからの `close()` は、観測できる挙動が同じである。所有するcomponentがすでに存在しない場合も、native windowは閉じる。内部の経路は [`component_lifecycle_design.md`](../design/runtime/component_lifecycle_design.md) §4i で述べる。

---

### `elwindui::ui::TrayIcon`

OS のタスクトレイ / メニューバー領域に常駐アイコンを配置するトップレベルホストコンポーネント（`Window` と同格であり、`UIElement` ではない）。`#[elwindui::component(inherits TrayIcon)]` によるホスト合成をサポートする。

#### プロパティとイベント

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `icon` | `Option<IconSource>` | OneWay | トレイアイコンとして表示する `IconSource`（`SystemIcon` / `ImageSource`）。既定値 `None` |
| `tooltip` | `Option<String>` | OneWay | ホバー時に表示するツールチップ。空文字列の指定でクリアする |
| `menu` | `Option<Menu>` | OneWay | コンテキストメニューとして表示する標準 `Menu`（既定値 `None`） |
| `menu_presentation` | `ContextMenuPresentation` | OneWay | `menu` の表示方式（`Native` / `Custom`、既定値 `Native`） |
| `popup` | `Option<ViewFactory>` | OneWay | 任意の `UIElement` ツリーを表示するポップアップ（`popup: view! { .. }` の宣言的記述に対応、既定値 `None`） |
| `popup_backdrop` | `SurfaceBackdrop` | OneWay | `popup` および `menu`（`ContextMenuPresentation::Custom`）を表示する `PopupSurface` の背景外観（既定値 `SurfaceBackdrop::System`）。表示中に変更した場合は開いているポップアップへも即時反映される |
| `on_click` | `fn()` | Event | 主クリック（左クリック）時に呼ばれるコールバック |

#### 操作の意味

- `menu` と `popup` は単独でも**同時指定**でも利用できる。
- **主クリック（Primary）**:
  - `popup` が設定されている場合: 自身のポップアップが表示中ならトグルで閉じ、非表示なら開く（`on_click` も設定されていれば発火する）。
  - `popup` が未設定かつ `on_click` が設定されている場合: `on_click` を発火する。
  - `popup`・`on_click` ともに未設定かつ `menu` が設定されている場合: `menu` を `menu_presentation` に従って表示する。
- **副クリック（Secondary）**:
  - 表示中のトレイポップアップがあれば先に閉じ、`menu` が設定されていれば `menu_presentation` に従って表示する。
- `popup` は開くたびに新しい `UIElement` サブツリーを構築し、`TrayIcon` の有効な `EnvironmentContext` から派生したポップアップ専用コンテキストに `PopupDismissAction`（`#[environment(popup_dismiss)]`）を設定してマウントする。トレイアイコンの画面アンカー矩形とモニター作業領域から配置を計算し、外クリック・Escape・`popup_dismiss`・トグルクリック・`close_popup()`・`hide()`・`close()` のいずれの経路でも内容をちょうど 1 回 unmount する。
- 変換不能なユーザー画像 `IconSource` は panic せずアイコン表示を省略し、`tooltip`・クリック・`menu`・`popup` の動作を維持する。

#### ライフサイクル

- `#[elwindui::component(inherits TrayIcon)]` のインスタンスは構築時点では未マウントであり、初回 `show()` 時に `application_environment()` から派生した `EnvironmentContext` でマウントして OS トレイへ表示する。
- `hide()`: トレイアイコンを非表示にし、表示中のトレイポップアップを閉じる。マウント状態と購読は維持し、再度の `show()` で再マウントせず再表示する。
- `close()`: 冪等な終端操作。表示中のトレイポップアップを閉じる → コンポーネントの `on_unmount` / 購読解除 → ネイティブトレイアイコンの破棄・保持解除を順に実行する。
- `close_popup()`: 現在開いているトレイポップアップ／カスタムメニューがあれば閉じる（開いていなければ no-op）。
- 表示中（`show()` 済みかつ `close()` 前）の `TrayIcon` が 1 つ以上存在する間、すべての `Window` が閉じられてもアプリケーションは自動終了しない。すべての `Window` と `TrayIcon` が閉じられたとき、または `elwindui::application::exit()` が呼ばれたときにアプリケーションは終了する。

<a id="application-menu"></a>

### `elwindui::ui::ApplicationMenu`

特定の `Window` に属さない、アプリケーションのメニューバーを表すトップレベルホストコンポーネント（`Window` と同格であり、`UIElement` ではない）。`#[elwindui::component(inherits ApplicationMenu)]` によるホスト合成をサポートする。macOSで、手前の `Window` に `menu_bar` がないとき、または `Window` が1つもないときに表示される（[表示されるメニューバー](#displayed-menu-bar)）。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `menu_bar` | `Option<MenuBar>` | OneWay | 表示するメニューバー。既定値 `None`。属性名を書かずに `MenuBar { .. }` を1つ置ける（[DSLでの設定](#menu-bar-in-dsl)） |

#### 例

```rust
#[elwindui::component(inherits ApplicationMenu)]
struct AppMenu {
    body: view! {
        MenuBar {
            MenuBarItem {
                text: "ファイル"
                Menu { MenuItem { text: "新規ウィンドウ", on_select: || open_window() } }
            }
        }
    },
}

// main
elwindui::new!(AppMenu()).show();
```

#### ライフサイクル

- インスタンスは構築時点では未マウントであり、初回 `show()` 時に `application_environment()` から派生した `EnvironmentContext` でマウントする。
- `show()`: 表示の対象にする。最初の `show()` から `close()` まで、アプリケーションがインスタンスを保持する。複数のインスタンスが表示の対象であるときは、最後に `show()` したものだけを使う。
- `hide()`: 表示の対象から外す。マウント状態と購読は維持する。表示の対象が残っていれば、その中で最後に `show()` したものを使う。
- `close()`: 冪等な終端操作。コンポーネントの `on_unmount` と購読解除、`menu_bar` の取り外し、保持の解除を順に行う。`close()` の後の `show()` と `menu_bar` の設定は何もしない。
- アプリケーションの自動終了には影響しない。`elwindui::application::exit()` は、保持しているすべての `ApplicationMenu` を閉じる。
- Windowsでは画面に何も表示しない。プロパティとライフサイクルの動作は同じである。

---

## 5. Layout

### `elwindui::ui::VerticalLayout`

子要素を上から下へ垂直方向に一列に配置するレイアウトコンテナ。`Layout` を継承し `children` および `background` を共有する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `spacing` | `Option<f32>` | OneWay | 子要素間の垂直スペーシング |

### `elwindui::ui::HorizontalLayout`

子要素を左から右へ水平方向に一列に配置するレイアウトコンテナ。`Layout` を継承し `children` および `background` を共有する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `spacing` | `Option<f32>` | OneWay | 子要素間の水平スペーシング |

<a id="grid"></a>

### `elwindui::ui::Grid`

行（Row）と列（Column）の格子状に子要素を配置するレイアウトコンテナ。`Layout` を継承し `children` および `background` を共有する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `rows` | `Vec<GridLength>` | OneTime | 行サイズ定義（`Auto`, `Fixed(f32)`, `Star(f32)`） |
| `columns` | `Vec<GridLength>` | OneTime | 列サイズ定義（`Auto`, `Fixed(f32)`, `Star(f32)`） |
| `row_spacing` | `Option<f32>` | OneTime | 隣接する行トラックの間隔（未指定時 `0.0`、先頭・末尾には加算しない） |
| `column_spacing` | `Option<f32>` | OneTime | 隣接する列トラックの間隔（未指定時 `0.0`、先頭・末尾には加算しない） |
| `row_constraints` | `Vec<GridTrackConstraint>` | OneTime | 行ごとの最小・最大サイズ制約 |
| `column_constraints` | `Vec<GridTrackConstraint>` | OneTime | 列ごとの最小・最大サイズ制約 |

#### Attached property

Gridの直下にある子要素は以下の添付プロパティを指定できる。

- `Grid::row`: 配置対象の行インデックス（0開始、既定値 `0`）
- `Grid::column`: 配置対象の列インデックス（0開始、既定値 `0`）

`GridTrackConstraint { min, max }` は Grid のトラックメタデータであり、対応する
行・列の実サイズを制約する。未指定の `min` は `0.0`、未指定の `max` は
`f32::INFINITY` として扱う。負の最小値は `0.0` に正規化され、非有限値は未指定として
扱われ、最大値が最小値より小さい場合は最小値まで引き上げられる。制約ベクタの不足要素は
無制約であり、現在の明示・暗黙トラック数を超える要素は効果を持たない。制約は通常の
Measure/Arrange の Fixed・Auto・Star 解決に適用される。Star が残余領域を分け合う規則は、下の
Arrange の段落で述べる。最小値の合計が利用可能領域を超える場合はオーバーフローを許容し、
最大値に達した Star が残る場合は余剰領域を未使用のままにする。

Measure は次の手順で行う。各子要素は原則として 1 回だけ測定される。例外は
Star 行 × Auto 列のセルで、Auto 行 × Star 列のセルと同時に存在する場合（循環ケース）に限り、2 回測定される。Auto
トラックのセルは無限の利用可能サイズで、Fixed トラックのセルは固定サイズで、Star トラックのセルは解決済みの
Star サイズで測定される。利用可能サイズが無限の軸では、Star トラックを Auto として扱う。各トラックの有効最小サイズは、制約の `min`
（Fixed トラックは制約で丸めた固定サイズ）から始まり、そのトラックで測定された子要素の DesiredSize まで
引き上げられる。引き上げ幅はそのセルの測定に使った利用可能サイズで頭打ちになる。したがって
Star トラックは解決済みの Star サイズを超えて引き上げられず、Fixed トラックは引き上げられない。Grid の DesiredSize は、各軸のトラックの有効最小サイズの合計に
spacing を加えたものであり、Star トラックも含む。したがって、Star トラックを持つ Grid は、親によって引き伸ばされない場合、
利用可能サイズいっぱいではなく内容のサイズになる。

Arrange は、直近の Measure が求めた各トラックの有効最小サイズを使う。Fixed トラックは
固定サイズ、Auto トラックは有効最小サイズになり、Star トラックは残りの領域を比率で分け合う。Star トラックは
有効最小サイズを下回らない。Star トラックは、最大サイズ÷比率の昇順で残りの領域を
分け合い、比率 0 の Star トラックは有効最小サイズになる。トラックの合計が最終サイズを超える場合は、
超過分を全トラックから均等に差し引く。有効最小サイズまでの余裕が小さいトラックから順に、残りの超過分を残りのトラック数で割った量だけ縮め、有効最小サイズで止まったトラックが縮められなかった分は、後のトラックが均等に引き受ける。例えば幅 300 に、有効最小サイズが 0、0、200 の比率 1 の Star が 3 つあれば、50、50、200 になる。
子要素の `Grid::row` / `Grid::column` を変更すると、親 Grid のレイアウトも無効化される。

Spacing は隣接トラック間の空白として Measure/Arrange に含まれ、各軸で `track_count - 1`
個だけ加算される。Track sizing に渡す利用可能サイズから spacing 合計を差し引き、Grid の
DesiredSize にはその合計を加える。Arrange では spacing を除いた領域でトラックを解決し、
各トラック後の子要素位置に spacing を加える。`resolved_row_sizes()` と
`resolved_column_sizes()` は spacing を含めず、実トラックのサイズだけを返す。値が負または
非有限の場合は `0.0` として扱う。

Grid は直近の成功した Arrange による実サイズを `resolved_row_sizes()` と
`resolved_column_sizes()` で読み取り専用に公開する。Arrange 前は空で、明示定義がない場合も
暗黙の 1 トラックを含む。行・列定義または制約の変更でレイアウトが無効化された場合、古い
解決済みサイズは公開されない。

#### 例

```rust
Grid {
    rows: [GridLength::Auto, GridLength::Star(1.0)]
    columns: [GridLength::Fixed(200.0), GridLength::Star(1.0)]
    children: [
        TextBlock {
            Grid::row: 0
            Grid::column: 0
            text: "Sidebar"
        },
        TextBlock {
            Grid::row: 0
            Grid::column: 1
            text: "Main Content"
        }
    ]
}
```

### `elwindui::ui::ScrollView`

スクロール可能な領域の中に単一のコンテンツ要素を配置するコンテナ。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `content` | `UIElement` | OneWay | スクロール表示対象のコンテンツ |
| `horizontal_scroll_enabled` | `Option<bool>` | OneWay | 水平スクロールの有効化 |
| `vertical_scroll_enabled` | `Option<bool>` | OneWay | 垂直スクロールの有効化 |

---

## 6. 表示

### `elwindui::ui::TextBlock`

テキストを表示する読み取り専用の表示要素。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | 表示テキスト |
| `text_alignment` | `Option<TextAlignment>` | OneWay | テキスト配置（`Left`, `Center`, `Right`, `Justified`） |
| `text_wrapping` | `TextWrapping` | OneWay | 既定値 `NoWrap`。`Wrap` / `WrapWholeWords` は利用可能幅で折り返す |

折り返し設定は文字の測定と描画で一致させる。変更は測定を無効化し、無制約の幅では自然幅を測定する。

`TextBlock` は `#[text_style]` を持ち、共通フォント属性（`font_family`, `font_size`, `font_weight`, `font_style`, `font_stretch`, `character_spacing`, `foreground`）が使用可能である。

### `elwindui::ui::Image`

ラスタ画像またはベクター画像を表示する要素。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `source` | `Option<ImageSource>` | OneWay | 画像データソース（ファイルパス/ビットマップ/VectorImage） |
| `stretch` | `Option<Stretch>` | OneWay | 拡大縮小ストレッチモード（`None`, `Fill`, `Uniform`, `UniformToFill`） |
| `rasterize` | `Option<VectorRasterizeMode>` | OneWay | ベクターラスタライズモード |

---

### `elwindui::ui::IconElement` / `IconSourceElement`

`IconElement` は backend-neutral な自己描画アイコン要素の抽象基底であり、直接構築できない。共通baseが所有するicon propertyは `foreground` だけであり、font-family/font-size/font-style/font-weight等のfont-specific propertyは含まない。これらは将来のderived `FontIcon` の責務である。共有可能な `IconSource` 値を Visual tree に配置する場合は、具象realization leafの `IconSourceElement` を使用する。

#### プロパティ

| Owner | 名前 | 型 | Binding | 説明 |
|---|---|---|---|---|
| `IconElement` | `foreground` | `Option<Brush>` | OneWay | monochrome な `SystemIcon` の描画 Brush。未指定時は Visual tree の foreground を継承する |
| `IconSourceElement` | `icon_source` | `Option<IconSource>` | OneWay | 表示する共有可能なアイコン値。`None` はアイコンを描画しない |

- `IconSource::System` の自然サイズは canonical geometry の 16×16 logical unitsであり、arranged boundsには縦横比を維持して収める。有効な local/inherited `foreground` が存在しない場合は、platform色を推測せず描画commandを生成しない。
- `IconSource::Image` の自然サイズは既存 `ImageSource` の intrinsic sizeとし、raster/vectorの既存描画経路を再利用する。`foreground` によるrecolorは行わない。
- `IconSource` は複数箇所で共有できるvalue typeだが、`IconSourceElement` は通常の `UIElement` と同様に一つのVisual parentだけが所有する。

---

## 7. 図形

<a id="rectangle"></a>

### `elwindui::ui::Rectangle`

長方形を描画する図形要素。`Shape` を継承し `fill`, `stroke`, `stroke_width` を共有する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `corner_radius` | `Option<f32>` | OneWay | 長方形の四角の角丸半径 |

<a id="ellipse"></a>

### `elwindui::ui::Ellipse`

楕円・円を描画する図形要素。`Shape` を継承し `fill`, `stroke`, `stroke_width` を共有する。

<a id="path"></a>

### `elwindui::ui::Path`

任意の輪郭を描画する図形要素。`Shape` を継承し `fill`, `stroke`, `stroke_width` を共有する。sealedであり、継承できない。

描画データの `graphics::Path` とは別の型である。`elwindui::core::graphics::*` と `elwindui::ui::*` の両方をglobで取り込むコードでは名前が曖昧になるので、使う側を明示的に `use` する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `data` | `Option<graphics::Path>` | OneWay | 描画する輪郭（[`graphics_spec.md`](graphics_spec.md) の `PathBuilder` で構築する）。`None` のときは何も描かず、自然サイズは0である |
| `fill_rule` | `Option<FillRule>` | OneWay | 塗りの内外判定。既定値 `EvenOdd` |
| `stretch` | `Option<Stretch>` | OneWay | 輪郭を配置サイズへ合わせる方法（`None`, `Fill`, `Uniform`, `UniformToFill`）。既定値 `None` |

#### 意味

- `stretch` が `None` のとき、輪郭を自身の座標のまま描く。自然サイズは、要素の原点から輪郭の右端・下端までに、線の太さの半分を加えた大きさである。
- それ以外のとき、輪郭の境界の左上を原点へ移し、線を含めた全体が配置サイズに合うように拡大縮小する。`Fill` は縦横を別々に、`Uniform` は収まる同じ倍率で、`UniformToFill` は覆う同じ倍率で合わせる。余った領域では中央に置き、はみ出す場合は左上から描いて要素の範囲でクリップする。
- 線の太さは `stretch` で変わらない。
- 平らな輪郭（幅または高さが0の輪郭）は、平らな軸の倍率を1とする。`Uniform` と `UniformToFill` は、この1ももう一方の軸の倍率と比べる。
- 線の太さが配置サイズ以上の軸では、輪郭を消さず、線の太さに合わせた大きさで描く。
- 計測時に上限のない軸は倍率を決めない。`Fill` ではその軸の倍率を1とし、`Uniform` と `UniformToFill` ではもう一方の軸の倍率に従う。
- `stroke` が未設定のとき、`stroke_width` はサイズに影響しない。
- `fill` と `stroke` のどちらかと `data` が設定されているとき、要素の矩形全体がhit test対象になる。

---

## 8. 入力

### `elwindui::ui::Button`

ユーザーによるクリック操作を受け付けるネイティブのプッシュボタン。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | ボタンのラベルテキスト |
| `enabled` | `Option<bool>` | OneWay | 有効/無効状態 |
| `role` | `Option<ButtonRole>` | OneWay | 強調役割（`Normal`, `Primary`, `Destructive`） |
| `is_default` | `Option<bool>` | OneWay | ウィンドウの既定ボタン指定 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_click` | `fn()` | ボタンクリック時に発火 |

#### 意味

- `role` はボタンの操作の意味的強調を表し、プラットフォーム固有のアクセント/破壊的表現にマップされる。
- `is_default` は Enter キーによる規定実行対象かを制御し、`role` とは独立している。
- `Button` は Core semantic tree 上で `AccessibilityRole::Button` となり、`text` を名前として
  公開する。`Activate` は通常の click path を一度だけ実行し、`Focus` は既存の Core focus
  ownership を通る。共通契約は [`accessibility_spec.md`](accessibility_spec.md) に従う。

#### 例

```rust
Button {
    text: "保存"
    role: ButtonRole::Primary
    on_click: vm.save_document
}
```

### `elwindui::ui::TextBox`

単一ラインのテキスト入力コントロール。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | TwoWay | 入力テキスト |
| `placeholder` | `Option<String>` | OneWay | プレースホルダーテキスト |
| `read_only` | `Option<bool>` | OneWay | 読み取り専用フラグ |
| `max_length` | `Option<u32>` | OneWay | 最大入力文字数制限 |
| `text_alignment` | `Option<TextAlignment>` | OneWay | 入力テキストの水平配置 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(String)` | テキスト変更時に発火 |

### `elwindui::ui::TextArea`

複数ラインのテキスト入力・編集コントロール。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | TwoWay | 入力テキスト内容 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(String)` | 内容変更時に発火 |

Accessibility では `TextInput` として現在の `text` を公開し、`SetText` は通常の property/event
path、`Focus` は既存の Core focus path を使用する。

### `elwindui::ui::PasswordBox`

マスク表示される安全なパスワード入力コントロール。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `password` | `String` | TwoWay | 入力パスワード文字列 |
| `placeholder` | `Option<String>` | OneWay | プレースホルダー |
| `max_length` | `Option<u32>` | OneWay | 最大入力文字数 |
| `reveal_enabled` | `Option<bool>` | OneWay | マスク解除表示ボタンの有効化（対応環境のみ） |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(String)` | 入力変更時に発火 |

Accessibility role は `SecureTextInput` とし、`password` の plaintext は semantic value、
fallback description、debug/diagnostic output、AX/UIA value のいずれにも公開しない。

### `elwindui::ui::CheckBox`

ON / OFF / （選択的）Indeterminate 状態を持つネイティブのチェックボックス。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | ラベルテキスト |
| `checked` | `CheckState` | TwoWay | チェック状態（`Unchecked`, `Checked`, `Indeterminate`） |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(CheckState)` | 状態変更時に発火 |

#### 意味

ユーザーのクリック操作は `Unchecked` と `Checked` の2状態間のみを切り替える。`Indeterminate`（中間状態）はプログラムからの状態表示専用である。`Indeterminate` を表示中のチェックボックスをユーザーがクリックすると、常に `Checked` になる（「すべて選択」の一般的な慣習。全 backend で同じ）。
Core semantic tree では `AccessibilityRole::CheckBox` として `Off` / `On` / `Mixed` を公開し、
`Activate` はこの通常の状態/event path を一度だけ実行する。

### `elwindui::ui::RadioButton`

同グループ内で相互排他的に選択されるラジオボタン。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | ラベルテキスト |
| `checked` | `bool` | TwoWay | 選択状態 |
| `group` | `Option<String>` | OneWay | 相互排他グループ識別名 |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(bool)` | 状態変更時に発火 |

`group` を変更すると、ボタンは元のグループから外れて新しいグループにだけ属する（空文字はどのグループにも属さない）。選択済みのボタンが別のグループに加わった場合は、そのボタンの選択を保ち、加わった先のグループで選択されていたボタンの選択を外す。

`on_change` のハンドラーの中で同じグループの別のボタンを選択した場合は、後からの選択が優先される。外側の選択処理はそこで止まり、選択が外れたボタンに古い `on_change(true)` を送らない。どのボタンでも、最後に届く通知は最終的な状態と一致する。

### `elwindui::ui::ToggleSwitch`

ON / OFF を切り替えるスイッチコントロール。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `is_on` | `bool` | TwoWay | スイッチのON/OFF状態 |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(bool)` | 状態変更時に発火 |

### `elwindui::ui::Slider`

範囲内の連続値を指定するスライダー。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `value` | `f32` | TwoWay | 現在の値 |
| `min` | `f32` | OneWay | 最小値 |
| `max` | `f32` | OneWay | 最大値 |
| `step` | `Option<f32>` | OneWay | 刻み値。未設定なら連続値 |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(f32)` | 値変更時に発火 |

アクセシビリティ操作（`SetValue` / `Increment` / `Decrement`）で要求された値は `min..=max` に丸めてから適用する。丸めた結果が現在値と同じ場合は、値を変えず `on_change` も発火しない。

#### 刻み値（`step`）

- 有限かつ 0 より大きい値だけが有効な刻み値になる。未設定、0 以下、NaN、無限大はいずれも刻みなし（連続値）として扱う。
- 刻み値が有効なとき、ユーザー操作で選べる値は `min + k × step`（`k` は整数）と `max` である。`max - min` が刻み値で割り切れなくても `max` は選べる。`min > max` の場合も、2 つのうち小さい方を基準にし、範囲の外には出ない。
- 刻み値に揃えるのはユーザー操作だけである。
  - ドラッグやキーボードで変えた値は、最も近い刻みの値に揃える。揃えた値が現在値と同じなら `on_change` は発火しない。
  - アクセシビリティの `SetValue` は、要求値を刻みに揃えてから適用する。`Increment` / `Decrement` は現在値から刻み値ぶん（刻みなしなら 1）増減した値を、刻みに揃えてから適用する。
- プログラムから設定した `value`（バインディング元からの値を含む）は刻みに揃えず、そのまま保持する。`step` を後から変更しても、現在の `value` は変えない。
- アクセシビリティ情報の値範囲には、有効な刻み値を `step` として公開する。

<a id="dropdown"></a>

### `elwindui::ui::Dropdown`

単一選択を行うドロップダウンリスト（ドロップダウンメニュー）。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `items` | `Vec<DropdownItem>` | OneWay | ドロップダウンの選択肢一覧 |
| `selected_index` | `usize` | TwoWay | 現在選択されているアイテムのインデックス |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_change` | `fn(usize)` | 選択インデックス変更時に発火 |

ユーザーが項目を選ぶと `selected_index` が更新され、`on_change`（TwoWay バインド）に新しい index を 1 回通知する。すでに選択中の index と同じなら通知しない。プログラムから `selected_index` を設定した場合は通知しない。項目一覧を変更しても `selected_index` はそのまま保たれ、ネイティブの表示にも再び反映される。アクセシビリティの値は選択中の項目の `text` になる。

### `elwindui::ui::DropdownItem`

`Dropdown` 内の個々の選択項目。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | 表示テキスト |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

---

## 9. Menu

### 項目リストの共通規則

`MenuBar::items`、`Menu::items`、`TabView` の `children` に共通する規則。

- ネイティブの表示は、常にリストの並び順と一致する。途中への挿入や並べ替えをした場合も同じである。
- 同じ項目（同じ `Rc`）は、1 つのリストに 1 回しか入れられない。すでに入っている項目を `add`・`insert`・`set_children` で入れようとすると、どのリストかを示すメッセージで panic し、リストは変更しない。ネイティブの項目は 2 か所に表示できないためである。項目を別の位置へ移すときは、先に削除してから入れ直す。
- 1 つの項目（同じ `Rc` の `MenuItem`・`MenuBarItem`・`TabViewItem`）は、同時に 1 つの親（それぞれ 1 つの `Menu`・`MenuBar`・`TabView`）にしか所属できない。別の、まだ生きている親に所属している項目を `add`・`insert`・`set_children` で入れようとすると、項目の種類と親の種類を示し、元の親から `remove`・`remove_at`・`clear` で外す必要があることを示すメッセージで panic する。この判定はネイティブ表示の有無に関係なく同じであり、拒否した場合はリスト・所属・選択・ネイティブ表示のいずれも変更しない。`set_children` は新しく入るすべての項目を先に判定し、1 つでも拒否されれば全体を拒否する。同一性は `Rc` で判定し、テキストや値が同じでも別のインスタンスは別の項目である。
- 項目の所属は、元の親の `remove`・`remove_at`・`clear` が完了した時点（ネイティブ表示からの取り外しとタブ内容の破棄が終わった後）、または元の親が破棄された時点で解除され、その後は別の親に入れられる。親の unmount や非表示では所属は解除されない。拒否された項目を自動で複製・移動することはない。同じ処理を複数のメニューで使いたい場合は、同じハンドラーやコマンドを参照する別の `MenuItem` インスタンスを作る。
- 同じ `Menu` を `context_menu` として複数の要素に設定し表示すること（Native / Custom のどちらでも）は、`MenuItem` を別の `Menu` に入れることとは異なり、制限されない。
- `DropdownItem` はネイティブの項目を持たないため、この所属の制限はなく、同じ `DropdownItem` を複数の `Dropdown` に入れられる。

### メニューの所属

- 1 つの `Menu`（同じ `Rc`）は、同時に 1 つの `MenuBarItem` の `submenu` にしかなれない。1 つの `MenuBar` は、同時に 1 つの `Window` または `ApplicationMenu` の `menu_bar` にしかなれない。別の、まだ生きている持ち主に付いているものを設定すると、種類と、先に外す必要があることを示すメッセージで panic する。この判定はネイティブ表示の有無に関係なく同じであり、拒否した場合は両方の持ち主とネイティブ表示のいずれも変更しない。
- 所属は、別の値への差し替えが完了した時点、`menu_bar` を `None` にした時点、持ち主の `Window` または `ApplicationMenu` の `close()` が完了した時点、持ち主が破棄された時点で解除され、その後は別の持ち主に付けられる。タイトルバーの閉じるボタンで閉じた場合も `close()` と同じである。`hide()` では解除されない。
- 同じ値をもう一度設定しても何も起きない。差し替えた後は、新しいものだけが表示される。
- `UIElement` の `context_menu` と `TrayIcon` の `menu` は `Menu` を所有しない。同じ `Menu` を複数の要素に設定でき、`submenu` になっている `Menu` も設定できる。

### `elwindui::ui::MenuBar`

メニューバー。`Window` または `ApplicationMenu` の `menu_bar` に設定する。

<a id="displayed-menu-bar"></a>

#### 表示されるメニューバー

Windowsでは、`Window` の `menu_bar` を、その `Window` の上端に表示する。

macOSでは、画面上部にアプリケーションで 1 つだけ表示する。表示するものは次の順で決める。「手前の `Window`」は、アプリケーションの中で最後にメインウィンドウになったか、最後に `show()` された `Window` である。`hide()` または `close()` すると手前ではなくなる。別のアプリケーションへの切り替え、ポップアップ、メニュー、ファイルダイアログでは変わらない。Dockingで切り離したペインのウィンドウは、手前の `Window` にならない。そのペインを操作しても、表示中のメニューバーとショートカットは変わらない。ペインを切り離した元の `Window` と別の `Window` が手前のときは、その別の `Window` のものが使われ続ける。

1. 手前の `Window` の `menu_bar`。
2. 表示の対象である `ApplicationMenu` の `menu_bar`。
3. どちらもなければ、現在の表示を変えない。ただし、表示中の `MenuBar` が持ち主から外れていれば（持ち主の `close()` を含む）、アプリケーション名のメニューだけを表示する。

手前でない `Window` の `menu_bar` を設定しても、表示は変わらない。アプリケーション名のメニュー（終了を含む）は、どの `MenuBar` を表示しても先頭に付く。

<a id="menu-bar-in-dsl"></a>

#### DSLでの設定

- `menu_bar` には `MenuBar { .. }` か `Rc<MenuBar>` の値を書く。`Option` の値は書けない。`None` は、Rustから `set_menu_bar(None)` で設定する。
- `ApplicationMenu` に属性名なしで置く `MenuBar` と、`MenuBarItem` に置く `Menu` は、`if`・`match`・`for` の中に書けない。切り替えるときは、中の `MenuItem` を `if` で分けるか、Rustから設定する。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `items` | `Vec<MenuBarItem>` | OneWay | 最上位メニュー項目のコレクション |

### `elwindui::ui::MenuBarItem`

メニューバー上の個々のトップレベル項目。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | メニュー表示名 |
| `submenu` | `Menu` | OneWay | クリック時に開く子メニュー |

<a id="menu"></a>

### `elwindui::ui::Menu`

`MenuItem` のコレクションを保持するメニュー。`MenuBarItem` のサブメニュー（`submenu`）および `UIElement` のコンテキストメニュー（`context_menu`）の双方で共通のセマンティックモデルとして再利用される。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `items` | `Vec<MenuItem>` | OneWay | メニュー項目のリスト |

### `elwindui::ui::MenuItem`

メニュー内の個々の実行可能項目。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `text` | `String` | OneWay | メニュー表示名 |
| `icon` | `Option<IconSource>` | OneWay | 任意の backend-neutral メニューアイコン。`MenuBar` submenu と `context_menu` の両方の表示に共通で使われる |
| `shortcut` | `Option<String>` | OneWay | キーボードショートカット記号（例: `"s"`, `"Cmd+S"`）。文法は下記 |
| `enabled` | `Option<bool>` | OneWay | 有効状態 |

`shortcut` の文法（大文字小文字を区別しない）:

- 英数字 1 文字（例: `"s"`）: プラットフォームの主修飾キー + その文字（macOS `Cmd+S`、Windows `Ctrl+S`）。
- `修飾+…+キー`（例: `"Cmd+Shift+S"`）: 修飾は `Cmd`/`Command`/`Ctrl`/`Control`（いずれも主修飾キー）、`Shift`、`Alt`/`Option`。キーは英数字 1 文字。
- 上記以外は未対応。バックエンドはアクセラレータを登録せず、表示する場合は指定文字列をそのまま表示する。指定と異なるキー組み合わせを表示・登録してはならない。

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_select` | `fn()` | メニュー選択時に発火 |

#### `IconSource` / `SystemIcon`

`icon` プロパティの型 `elwindui::core::graphics::IconSource` は、ユーザー定義アイコンとシステム定義アイコンの両方を表す backend-neutral な value type である。値型としての詳細（`ImageSource` との関係、`SystemIcon` variant 一覧）は [Graphics Specification §9 Icons](graphics_spec.md#9-icons) を正とする。本節は `MenuItem.icon` としての normative な公開契約のみを定義する。

```rust
pub enum IconSource {
    System(SystemIcon),
    Image(ImageSource),
}
```

- `IconSource::Image(ImageSource)`: 既存の `ImageSource::Raster(BitmapImage)` / `ImageSource::Vector(VectorImage)` をそのまま利用する。
- `IconSource::System(SystemIcon)`: `SystemIcon` は semantic な `#[non_exhaustive]` enum であり、**backend 固有の識別子（SF Symbol 名、WinUI `Symbol` 名、GTK icon 名等）を一切公開しない**。初期リリースで許可される variant は `Add`, `Remove`, `Delete`, `Edit`, `Copy`, `Cut`, `Paste`, `Undo`, `Redo`, `Search`, `Settings`, `Refresh` の12種のみであり、ElwindUI が対象とする全 backend(AppKit / WinUI 3 / GTK4)間で同一の意味として表現可能な subset に限定される。

#### Native / Custom 表示の意味

`context_menu_presentation`(`UIElement` 共通プロパティ、本書 §2 参照)の値に関わらず、同一の `MenuItem.icon` が表示される。

- `ContextMenuPresentation::Native`(および `MenuBarItem.submenu`): backend のネイティブメニューアイテムの native icon slot(AppKit `NSMenuItem.image` / WinUI 3 `MenuFlyoutItem.Icon`)に、`SystemIcon` は OS/toolkit のシステムアイコン(SF Symbols / `SymbolIcon`)として、ユーザー定義アイコンは native な 16×16 相当サイズの画像として反映される。
- `ContextMenuPresentation::Custom`: 全 backend 共通の 16×16 DIP の leading icon slot として表示される。`SystemIcon` は ElwindUI 自身の単色ベクターアイコンで描画され(OS のネイティブシステムアイコンそのものではない)、ユーザー定義アイコンはそのまま `ImageSource` として描画される。メニュー内の項目が1つでも `icon` を持てば、全ての行に同じ leading slot が予約される(icon を持たない行は空スロットのまま、ラベルの位置は揃う)。メニュー全体に `icon` を持つ項目が1つも無ければ、leading slot 自体を作らず既存のレイアウトを維持する。

#### 失敗時の挙動

アイコンは補助情報であり、失敗が `MenuItem` 自体の失敗に昇格することはない。

- ユーザー定義アイコンのデコード/ラスタライズに失敗した場合: アイコンを表示しないが、`text`/`enabled`/`shortcut`/`on_select` は通常通り機能する。パニックせず、`MenuItem` を削除しない。
- ネイティブ `SystemIcon` ルックアップ(例: SF Symbol)が実行時に失敗した場合: アイコンを省略し、`MenuItem` は正常に残る。ただし、ある `SystemIcon` variant に対して backend 側の mapping 自体が存在しないことは実行時 fallback で隠してはならず、compile-time/design defect として扱う。

`icon` の repeated mutation(`set_icon(Some(a))` → `set_icon(Some(b))` → `set_icon(None)`)は、都度アイコンを差し替え/クリアするのみで、`text`/`enabled`/`shortcut`/`on_select` の状態には影響しない。

`MenuBarItem` 自体には `icon` プロパティを追加しない。

---

<a id="tabs"></a>
## 10. タブ

### `elwindui::ui::TabView`

複数のタブページを切り替えて表示するコンテナ。OS 標準のタブ外観（AppKit は `NSTabView` の埋め込みタブ、WinUI 3 は `TabView`）でページ切替だけを提供し、外観は各 OS に委ねる。タブの追加ボタン・クローズボタン・関連するアクセシビリティ操作・ネイティブのクローズショートカット（中クリック・`Ctrl+F4` 等）・ドラッグによる並べ替えは提供しない。追加・クローズ操作が必要な場合は `elwindui_custom_controls::CustomTabView` を使う。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `children` | `Vec<TabViewItem>` | OneWay | タブ項目のリスト |
| `selected_index` | `usize` | TwoWay | 現在アクティブなタブのインデックス |

#### イベント

| 名前 | 型 | 説明 |
|---|---|---|
| `on_select` | `fn(usize)` | アクティブタブ切り替え時に発火 |

#### 選択の規則

- ユーザーがタブを選択すると、`selected_index` のバインドの有無に関係なく、そのタブの内容が表示される（`on_select` / バインドへの通知はその後）。
- ページが隠れることで実行される `on_lost_focus` などのハンドラーが、別のタブを選んだ場合は、そのハンドラーの選択が優先し、もとの選択は通知しない。
- タブを削除しても、選択中のタブが残っていれば選択はそのタブのまま維持し、`selected_index` を新しい位置に更新する。
- 選択中のタブ自体が削除された場合は、削除前と同じ index にあるタブ（末尾だった場合は新しい末尾のタブ）を選択する。すべてのタブが無くなった場合は何も選択しない。
- いずれの場合も、ネイティブの選択・`selected_index`・表示される内容は一致し、index が変わったときは `on_select`（TwoWay バインド）に新しい index を 1 回通知する。
- 削除の前後で index が変わらない場合（選択中のタブが削除され、同じ index のタブが選ばれた場合など）は通知しない。プログラムから `selected_index` を設定した場合も通知しない。
- タブの削除によって実行される `on_unmount` などのハンドラーの中でさらにタブを追加・削除した場合も、選択は最後の変更の結果で決まり、通知は最終的な index について 1 回だけ行う。
- 表示中のタブの `header` を後から変更すると、そのタブの表示にも反映される。
- 選択の変更によって、フォーカスを保持する要素を含むページが表示されなくなった場合、フォーカスは `TabView` へ移る。`TabView` がフォーカスを受け取れない場合は、フォーカスを解除する。ページ内の `ScrollView` の中の要素がフォーカスを保持していた場合も同じである。タブの削除によって表示されなくなった場合は、フォーカスを解除するだけで `TabView` へは移さない。
- 選択 index がリストの範囲外（空のリストを含む）の場合、どのタブも選択されず、内容も表示しない。この値は正規化せず保持し、通知もしない。
- タブのリストは「9. Menu」の項目リストの共通規則に従う（表示順はリストと一致し、同じタブを 2 回入れる、または別の `TabView` に所属中のタブを入れると panic する）。既存のタブを並べ替えても、各タブの内容は作り直さない。

### `elwindui::ui::TabViewItem`

`TabView` 内の1つのタブヘッダーおよびコンテンツのペア。

#### プロパティ

| 名前 | 型 | Binding | 説明 |
|---|---|---|---|
| `header` | `String` | OneWay | タブタイトル |
| `content` | `UIElement` | OneWay | タブ選択時に表示される子UI |

---

## 11. 関連仕様

- [DSL Specification](dsl_spec.md) - ElwindUI DSL の構文・バインディングルール
- [Graphics Specification](graphics_spec.md) - `Color`, `Brush`, `Path`, `BitmapImage`, `IconSource` などの描画仕様
- [Platform Specification](platform_spec.md) - OSサービス（ファイルダイアログ等）の仕様

## Animationとtransitionの参照先

`UIElement` 共通の `opacity`、`visual_transform`、`transform_origin`、presentationを反映したlayout・描画・hit testの挙動、ActiveとExitingの参加の違いは、[`animation_spec.md`](animation_spec.md) で定める。本書では再定義しない。
