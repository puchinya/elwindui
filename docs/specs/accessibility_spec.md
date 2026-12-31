# ElwindUI Accessibility 仕様

## 1. 範囲と所有

Accessibilityは、採用済みの0.1.0の公開contractである。意味的なaccessibility treeは `elwindui-core` が所有する。このtreeはCoreの `UIElement` treeから導出され、role、名前、値、状態、bounds、子、対応するactionの唯一の正本である。AppKit AXとWinUI 3 UIAは、この不変の意味的状態を投影したものであり、native widgetの階層を正式なaccessibility treeとして扱うことはない。

このcontractは、個々の意味を持つcontrol、presentation用要素の走査、`List`/`ListItem` の組を対象とする。その他の複合的なMenu/Tab/tree/gridの意味は、この最初の範囲では要求しない。

## 2. 公開identityとデータモデル

すべての `UIElement` は、構築時にプロセス全体で一意の `AccessibilityId` を1つ受け取る。このidentityはCore要素の寿命の間変わらず、プロパティの変更や並べ替えの後も維持され、`render_group_id` として再利用されない。取り除かれた要素のIDは無効になり、別の要素に割り当て直されることはない。

公開の意味モデルは次のとおり。

```rust
pub struct AccessibilityId(u64);

pub enum AccessibilityRole {
    Button, StaticText, TextInput, SecureTextInput, CheckBox,
    RadioButton, Switch, Slider, ComboBox, Group, Tab,
    List, ListItem,
}

pub enum AccessibilityCheckState { Off, On, Mixed }

pub struct ValueRange {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
}

pub enum AccessibilityChildBehavior { Automatic, Ignore, Contain }

pub enum AccessibilityActionKind {
    Activate, Increment, Decrement, SetValue, SetText, Focus,
    Expand, Collapse, Select,
}

pub enum AccessibilityAction {
    Activate, Increment, Decrement, SetValue(f64), SetText(String),
    Focus, Expand, Collapse, Select,
}

pub struct AccessibilityState {
    pub disabled: bool,
    pub focused: bool,
    pub checked: Option<AccessibilityCheckState>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub read_only: bool,
    pub value_range: Option<ValueRange>,
}

pub struct AccessibilitySemantics {
    pub role: AccessibilityRole,
    pub label: Option<String>,
    pub value: Option<String>,
    pub hint: Option<String>,
    pub identifier: Option<String>,
    pub state: AccessibilityState,
    pub child_behavior: AccessibilityChildBehavior,
    pub actions: Vec<AccessibilityActionKind>,
}
```

backendは、不変のsnapshotを読み取る。

```rust
pub struct AccessibilitySnapshotNode {
    pub id: AccessibilityId,
    pub semantics: AccessibilitySemantics,
    pub bounds_in_root: Rect,
    pub children: Vec<AccessibilitySnapshotNode>,
}

pub struct AccessibilitySnapshot { pub roots: Vec<AccessibilitySnapshotNode> }
```

公開snapshotは、native handle、生ポインタ、Coreの所有オブジェクトを含まない。

## 3. UIElementのカスタマイズ

すべての `UIElement` は、次の通常のプロパティと1つのcallbackを継承する。

| プロパティ | 型 | 意味 |
|---|---|---|
| `accessibility_role` | `Option<AccessibilityRole>` | 明示的な意味的role。透過的な要素を、意味を持つ要素にする |
| `accessibility_label` | `Option<String>` | アクセシブルな名前 |
| `accessibility_value` | `Option<String>` | アクセシブルな値 |
| `accessibility_hint` | `Option<String>` | 使い方の補足 |
| `accessibility_identifier` | `Option<String>` | アプリケーションが与える、自動化のための安定した識別子 |
| `accessibility_hidden` | `Option<bool>` | trueのとき、要素とすべての子孫を除外する |
| `accessibility_children` | `Option<AccessibilityChildBehavior>` | 子の投影方針 |
| `on_accessibility_action` | `fn(AccessibilityAction)` | アプリケーション側のactionのfallback callback |

これらはDSLの通常のプロパティとイベントであり、setterの意味も通常と同じである。DSLにaccessibility専用の構文はない。

要素が本来持つ意味は、オーバーライド可能なCoreのhookで実装する。

```rust
fn accessibility_intrinsic_semantics(&self) -> Option<AccessibilitySemantics>;
fn perform_accessibility_action(&self, action: AccessibilityAction) -> bool;
```

明示的なプロパティは、本来の意味を上書きまたは補足する。actionは先に組み込みのhookへ渡し、hookが `false` を返したときだけ利用者のcallbackを呼ぶ。したがって、プラットフォームの1回のactionで二重に起動することはない。

## 4. 参加と走査

snapshotは、Coreのvisual状態とvisualの子から構築する。ノードが `Visibility::Collapsed` の場合、inactiveなhost部分木に属する場合、`VisualParticipation::Exiting` の場合、または `accessibility_hidden == true` の場合、そのノードと子孫を除外する。

本来の意味も明示的なroleも持たない要素は、透過的なpresentationノードである。その子孫のうち意味を持つものは、順序を保って引き上げられる。Layout、Shape、Canvasは既定で透過的である。明示的なroleを付けると、native controlがなくても自前描画の要素が意味を持つ。

`Automatic` は、透過的な子孫を引き上げ、論理controlと重複するtemplate内部の装飾を抑止する。`Ignore` は、現在の意味ノードを残し、意味を持つ子孫を省く。`Contain` は、現在のノードと意味を持つ子孫を残す。`Combine` の挙動はない。

templateを通じて見つかる投影contentも、同じ除外規則に従う。collapsed、退場中、または非表示のtemplate要素の下にあるcontent（例: 選択されていないtabのページ）は公開しない。

template rootと `ContentPresenter` は、presentationのための仕組みである。template付きcontrolやその論理contentについて、重複した公開ノードを作らない。複数のpresentation経路から同じ要素に到達できる場合も、その `AccessibilityId` は1度だけ出力する。

論理的に取り除くと、意味は直ちに除かれる。退場transitionがvisualを残すことはあるが、退場中の要素はsnapshotに現れず、accessibility actionを受け取れない。

controlが、自身の入れ子のhost木に載せるcontent（nativeの `TabView` のページ、nativeの `ScrollView` のcontent）は、独自のruntimeとsnapshotを持つが、所有するhostの意味treeの一部として投影する。activeな入れ子host木の意味ノードは、ownerの位置に現れる。具体的には、ownerとそのvisual祖先のうち最も近い意味ノードの下で、そのノードの意味を持つ子のうちownerより前にあるものの後に並ぶ。入れ子のroot自体は透過的である。inactiveまたは退役した入れ子hostは何も出力しない。所有するhostの走査がownerを除外する場合（collapsed、hidden、`Exiting`、`Ignore` の下、またはowner自身が `Ignore`）は、入れ子のcontentも抑止する。

## 5. 組み込みの意味

0.1.0の最小の対応は次のとおり。

| 型 | Role | 必須の意味とaction |
|---|---|---|
| `TextBlock` | `StaticText` | 表示中のテキスト。actionなし |
| `Button` | `Button` | テキストのラベル。`Activate` は既存のclick経路を使う。フォーカス可能なら `Focus` |
| `TextArea` | `TextInput` | 現在のテキスト。`SetText` は通常のプロパティ・イベント経路を使う。`Focus` |
| `PasswordBox` | `SecureTextInput` | 該当する場合のFocusだけ。平文は決して公開しない |
| `CheckBox` | `CheckBox` | 対応する場合は `Off`/`On`/`Mixed`。`Activate` は通常の状態・イベント経路を使う |
| `RadioButton` | `RadioButton` | checked・selectedの状態。Coreが対応する場合は `Activate`/`Select` |
| `ToggleSwitch` | `Switch` | checkedの状態。`Activate` |
| `Slider` | `Slider` | 現在値・最小・最大・step。`SetValue`/`Increment`/`Decrement` は通常の値の経路を使う |
| `Dropdown` | `ComboBox` | ラベルと選択中の値。既存のCore APIで実行できるactionだけ |

`TabList` は、切り替えられるtabの一覧である（nativeの `TabView` と `CustomTabView`）。子は、表示順の各 `Tab`、続いて選択中のページのcontentの順に並ぶ（`CustomTabView` の追加ボタンなどは、その間に自身の位置で現れる）。選択していないページのcontentは公開しない。nativeの `TabView` は `Focus` に対応し、`TabView` がfocusを持つ間、`TabList` がfocus中になる。

`Tab` は、tab listの1つのtabである（`TabViewItem`、`CustomTabViewItem`。[`custom_controls_spec.md`](custom_controls_spec.md) 参照）。ラベルはtabのheaderであり、`selected` は表示中のtabかどうかを示し、`Activate`/`Select` はそのtabを選択する。選択は利用者のクリックと同じ通知経路を通り、選択中のtabを選んでも通知しない。`TabViewItem` は `UIElement` ではないため、その意味は所有する `TabView` が公開する。並べ替えやheaderの変更でidentityは変わらない。`TabView` が無効なら、そのtabも無効である。

`List` は行のリスト、`ListItem` はその1行である（`CustomListView`）。行のラベルは、そのcontentが公開するテキストである。`Activate` はタップと同じ動作をする。選択が有効なら、`selected` は選択中の行かどうかを示し、`Select` はその行を選択する。treeに含まれるのは、実在する行（表示中の行とその前後の数行）だけである。

accessibility actionが、値の範囲制限、状態、イベントについて第2の方針を持ち込むことはない。組み込みのactionは、通常の入力と同じ公開Coreの変更・イベント経路を呼ばなければならない。

## 6. Focus、action、再入

`Focus` は、hostごとの既存のCoreのfocus所有と、通常のbackendのfocus同期を通る。accessibilityが第2のfocus管理を持つことはない。

actionが届くのは、対象が現在もhostに属し、意味treeに参加している間だけである。先に組み込みのhookが動き、それが `false` を返した場合に利用者のcallbackが動く。callbackは、対象の削除、focusの変更、子の変更、値の変更を行ってよい。このような再入による変更は正当であり、panicしてはならない。未知または無効なIDには、未対応・`false` を返す。native widgetのactionへfallbackすることはない。

## 7. 座標

`bounds_in_root` は、host rootの座標での軸平行な外接矩形である。祖先のオフセットとpresentation transformを含むCoreの配置・presentationの座標から、描画およびhit testingと同じtransformの意味で計算する。adapterは、hostの既存の座標変換を使ってroot座標をスクリーン座標へ変換する。タイトルバーやウィンドウ装飾の寸法を推測で補うことはない。layout前、または座標が得られない場合、空のboundsは正当である。

## 8. プライバシーとbackendの同等性

`PasswordBox` の平文は、意味的な値、代替のラベル・説明、snapshot、debug表示、診断、ログ、E2Eの証跡、AXの値、UIAの値のいずれにも現れてはならない。

AppKitとWinUI 3は、同等の意味的role、名前、値、状態、識別子、子、boundsの意味、focusの挙動、対応するactionを公開しなければならない。プラットフォームのpattern名やroleの定数は異なってよいが、backendがpatternを公開してよいのは、Coreのノードが対応するactionを公開し、実行できる場合だけである。adapterが失敗しても、Coreの意味を変えたり、nativeの生のaccessibilityへfallbackしたりしてはならない。

AppKitは、`TabList` を `AXTabGroup` として公開し、`AXTabs` はそのtabを、`AXValue` は選択中のtabを返す。WinUI 3は、`TabList` をUIAのcontrol type `Tab` で公開する。UIAの選択コンテナ（`ISelectionProvider`）は提供しない。

AppKitは、`Tab` をsubrole `AXTabButton` の `AXRadioButton` として公開し、`AXValue` は選択中のtabで1、それ以外で0とする。WinUI 3は、`Tab` をUIAのcontrol type `TabItem` とSelectionItem patternで公開する（`IsSelected` は `state.selected` に従い、`Select` はCoreの `Select` actionを実行する）。

AppKitは、`List` を `AXList`、`ListItem` を `AXSelected` 付きの `AXGroup` として公開する。macOSにはリスト項目のroleがないためである。WinUI 3は、UIAのcontrol type `List` と `ListItem` で公開し、`ListItem` には `Tab` と同じ条件でSelectionItem patternを付ける。UIAの選択コンテナと項目の位置（`PositionInSet`、`ItemContainer`）は提供しない。

## 9. hostのライフサイクル

hostに載ったrootは、それぞれ独自の意味treeを持つ。プロパティ・状態・layout、focus、子の順序、activeの切り替え、visibility、退場の開始による変化は、treeを更新する。更新はまとめて行ってよいが、意味treeからの要素の除去は同期的である。accessibilityが要素の寿命を延ばすことはない。

hostの破棄後に遅れて届いたプラットフォームからの問い合わせには、安全に「利用できない」と返す。runtimeの所有と破棄の順序は [`accessibility_design.md`](../design/runtime/accessibility_design.md) で述べる。
