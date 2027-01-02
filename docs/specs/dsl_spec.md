# ElwindUIL DSL仕様書

Rust向けGUIフレームワーク(Elwind)のための宣言的レイアウト記述言語(ElwindUIL)の構文・意味論の仕様書。
Rustの構文・慣習に寄せることで学習コストを下げつつ、機械可読性・事前検証性を重視した設計。

本書はDSLの構文・静的検証ルールのみを対象とする。バックエンド抽象化・`elwindui-core`ランタイム・ライフサイクル・Store/ViewModel/MVVM等のGUIフレームワーク本体の設計は `docs/design/README.md`、標準UI要素(`Window`/`Button`等)は `docs/specs/ui_spec.md`、グラフィックス型・描画モデルは `docs/specs/graphics_spec.md`、OS機能(ファイルダイアログ等)は `docs/specs/platform_spec.md`、コード生成・LSP・プレビュー・ホットリロード等のツールチェーンは `docs/design/tools/*.md` を参照。

---

## 1. 設計目標

- マシンが読みやすい(静的解析・型検査・網羅性検査がしやすい)
- 人が読みやすい(Rust経験者にとって既視感のある構文)
- 冗長度が低い
- GUIの親子関係を自然に表現できる
- 部品(コンポーネント)を定義し、パラメータ付きで再利用できる
- パラメータから他の属性値を計算できる
- スタイルシート的な制御文による要素生成ができる
- 多言語対応を言語仕様に統合する
- 他コンポーネントのインポートができる
- パラメータ(実体化時固定)とプロパティ(実行時可変)を区別できる
- 値制約を数式的に、かつ静的検査可能な形で定義できる
- 値候補がある場合は列挙体(enum)として定義できる

---

## 2. 基本構造

ElwindUILは通常のRustファイル中で属性マクロ`#[elwindui::component]`を使って書く。**これが唯一サポートされる記法であり、Rustのソースファイル以外の独自テキスト形式は存在しない。** 要素はRustの構造体リテラルに似た記法で記述し、ネストがそのまま親子関係になる。

`body: view!`は通常のcomponent compositionであり、`template: template_view!(|alias: Self| { ... })`は
Control-derived componentの型レベルdefault `ControlTemplate<Self>`宣言である。両者は別の
authoring slotであり、同じcomponentに同時に指定できない。Control-derivedのvisual chromeは
`template`で宣言し、`body`はmigration diagnosticでrejectする。Layout-derived componentの
ordinary body compositionは従来通り有効である。

templateを持つcomponentのuse-siteで書かれたbare childは、templateとは独立してeffective
`#[content(...)]`へlowerされる。`ContentControl`ではbare childがlogical `content`になり、template
rootにはならない。`ContentPresenter`がtemplate内に静的に1つある場合だけ、そのlogical contentが
Visual表示される。

```rust
#[elwindui::component]
struct Greeting {
    body: view! {
        HorizontalLayout {
            TextBlock { text: "Hello" }
            Button { text: "OK" }
        }
    }
}

#[elwindui::component]
impl Greeting {}
```

- 属性は `key: value` 形式
- カンマ・改行はどちらも区切りとして等価
- 単純な識別子・リテラルの参照は `${}` 不要。演算や結合を含む式のみ `format!` 等を使う
- `view!`は通常のcomponent compositionを記述する`body`型位置で使い、通常のRustコードから単独macroとして呼び出すことはできない。`template_view!`は別の式macroであり、`|alias: Target|`ヘッダーで明示したtargetの`ControlTemplate<Target>`値を生成する
- **`#[elwindui::component] impl Name {}` は、メソッドが1つも無くても常に必須。** 省略すると`Name`というcomponent型は成立しない。本書の以降のコード例は空`impl`も省略しない

```rust
#[elwindui::component]
struct Label {
    #[prop]
    label: String,

    body: view! {
        VerticalLayout {
            TextBlock { text: label }                  // 単純参照
            TextBlock { text: format!("{label}!") }    // 式はformat!マクロで明示
        }
    }
}

#[elwindui::component]
impl Label {}
```

マクロの内部パイプラインは[`codegen_design.md`](../design/tools/codegen_design.md)を参照。

### 名前空間:Rustのクレート名前空間規則にそのまま従う

上記の`HorizontalLayout`/`TextBlock`/`Button`のような標準UI要素(ビルトイン)は、DSL専用の疑似名前空間を持たない。実体は通常のRustアイテムであり、名前解決はRustのクレート名前空間規則にそのまま従う。正準パスは常に **`elwindui::ui::<Name>`** であり、バックエンド非依存のビルトイン(`VerticalLayout`/`TextBlock`/`Grid`ほか)でもネイティブビルトイン(`Window`/`Button`/`TabView`ほか)でも、また有効なバックエンド(`elwindui`クレートのCargoフィーチャ`backend-appkit`/`backend-winui3`/`backend-gtk4`で選択)がどれでも変わらない。

`view! { .. }`の中では、ビルトインを`HorizontalLayout { .. }`のように裸の名前で書ける。ファサードの構成と裸の名前を解決する仕組みは[`codegen_design.md`](../design/tools/codegen_design.md) §3.5を参照。

裸の名前で書けるのはビルトインだけである。ユーザー定義のcomponent・`enum`・viewmodelは通常のRustアイテムとして自分のファイル・モジュールに存在し、他のファイルから参照する場合は通常のRustの`use`/可視性規則にそのまま従う(§11参照)。同様に、`view!`の外——自分で書く通常のRustコード、例えば`main`関数やcomponentの`impl`ブロック——からビルトインの拡張トレイト(インスタンスメソッド呼び出しに必要な`WindowExt`等)を使う場合は、その都度Rustの通常の`use`で明示的にインポートする:

```rust
use elwindui::ui::WindowExt;   // .set_title(..) 等のインスタンスメソッドを呼ぶために必要

window.set_title("Hello");
```

OS機能(ファイルダイアログ等)も同様に実在するモジュールパスを持つ。正準パスは**`elwindui::platform::<機能>`**で、こちらも明示的にインポートする:

```rust
use elwindui::platform;

if let Some(path) = platform::file_dialog::open().await {
    // ...
}
```

### 外部componentのqualified path

別crateが公開する生成済みcomponentは、`view!`内でcrate-qualifiedな型pathを使って記述できる:

```rust
elwindui_custom_controls::CustomTabView {
    elwindui_custom_controls::CustomTabViewItem { header: "Document" }
}
```

構築に使うRust型pathはauthorが書いたpathそのものであり、最終的な型解決と可視性は通常のRustの規則に従う。
crateのエイリアスやネストしたmodule path(`some_alias::widgets::Thing`)も使える。property、`#[content(...)]`、
event、two-way、変更時の再同期、dynamic contentは、同一crateのcomponentと同じように使える。別crateから設定
できるのは、componentが自分で公開する`#[prop]`/`#[content]`であり、`#[computed]`/`#[state]`/`#[environment]`は
外部から書き込めない。

裸のunqualified nameを、任意の`use`先crateのcomponentとして推測して扱うことは保証しない。

外部生成componentのnamed constructionは`elwindui::new!`が担当する。`new!(Type(...))`の括弧内は
フィールド名と通常のRust式によるnamed argumentだけで構成し、引数の記述順は宣言順でなくてよい。
`#[param]`で初期化式を持たないfieldはrequiredな固定constructor input、
`#[param(default = expr)]`はoptionalな固定constructor inputとなる。`#[bindable]`もrequiredな
固定owner identityとして同じconstructor shapeに含まれる。一方、通常の`#[prop]`はconstructor inputへ
昇格せず、初期値を持つ場合も持たない場合もruntime-mutableな公開propertyのままである。

`new!`の初期化は、required Param/Bindable、defaulted Param、named Prop/contentの初期値、mountの順に行われる。
Paramの初期値とconstruction時のProp/content値はmount前に格納され、通常のproperty notification・resync・
ユーザーcallbackを発火しない。mount後のProp setterは通常のruntime mutationとして通知と依存viewのresyncを行う。
Propの型は宣言型そのものを使い、`Option<T>`を`T`へ縮めたり、contentをconstructor Paramへ変換したりしない。

例えば次のように書ける:

```rust
let card = elwindui::new!(some_alias::widgets::Card(
    count: 12000,
    title: "売上".to_string(),
));
```

required fieldの欠落、未知field、getter-only/computed/stateなど書き込み不可field、重複fieldは静的エラー
となる。位置引数、`=`形式、children/dynamic/binding構文は`new!`では許可しない。

`new!`には、componentが継承した入力も名前で渡せる(Issue #464)。渡せるのは、基底から自動転送される必須の
`#[param]`/`#[bindable]`(「基底の必須入力の自動転送」参照)と、祖先が宣言した既定値付き`#[param]`・`#[prop]`
(builtinの`background`などを含む)である。同一クレートでも別クレートでも、何段の継承でも同じである。
途中のclassが設定した任意の入力に渡した値は、使用箇所の値として優先される。
継承した既定値付き`#[param]`の`Option<T>`には、`T`の値も`Option<T>`の値も書け、どちらかは値の型で決まる。
`#[prop]`の`Option<T>`には、自身のものも継承したものも`Option<T>`の値を書く(`Some(4)`)。`Option<String>`だけは文字列も書け、継承した`Option<String>`への`x.into()`は文字列への変換とみなす。受け取る側が型を決める値
(`x.into()`、`text.parse().unwrap()`と`try_into()`の同じ形、`xs.iter().sum()`のように標準のiteratorのメソッド、`clone()`、範囲に直接続く
`sum()`/`product()`/`collect()`、`Rc::new(|x| ..)`)は、既定値付き`#[param]`では`T`、`#[prop]`では`Option<T>`とみなす。同じ名前の
自作のメソッド(`shop.product()`)と区別できないので、変数やfieldに入れたiteratorや、iteratorを返す自作のメソッドに続けるときは型を書く
(`it.sum::<i64>()`)。
component自身が宣言した入力の値は、宣言した型の式で書く(`x.into()`や`Default::default()`の型は、宣言した型で決まる)。`String`の入力への`x.into()`は、標準の`Into`による変換とみなす。`into`という名前の自作のメソッドが`String`以外を返すときは、`.to_string()`を付ける。`String`と`Option<String>`の入力では、自身のものも継承したものも、`text.parse().unwrap()`の型は決まらないので、`parse::<String>()`と書く。
`#[param]`の`Option<T>`には`T`型のリテラルなども書け、`Option<String>`には文字列リテラル、`format!(..)`、`.to_string()`も書ける。
ウィンドウのように`UIElement`でないbuiltin(`Window`、`TrayIcon`、`ApplicationMenu`)自身のpropertyは、構築した後にsetterで設定する。

外部生成componentが`#[content]`に具体的な`Vec<Rc<T>>`を公開する場合、`for`/`if`/`match`のdynamic contentを
書ける。1回の更新による変更は、完了後に通常のproperty notificationを一度だけ発行する。ただし、このcontent
fieldを継承するだけのderived componentでは、dynamic contentを使えずコンパイルエラーになる
([Issue #194](https://github.com/puchinya/elwindui/issues/194))。

shape macroとconstructor ABIの内部方式は[`codegen_design.md`](../design/tools/codegen_design.md) §3.2を参照。

#### 生成componentのbasename identity境界（Issue #193 / C1 follow-up）

同一crate内の異なるmoduleに、同じbasename(型名)を持つ生成componentを複数定義することは、現時点では保証しない。
Rustの一般的な制約ではなくElwindUIの現在の制限であり、[Issue #196](https://github.com/puchinya/elwindui/issues/196)
で扱う。crate内で名前が一意なcomponent、qualifiedな外部component、ネストしたmodule path、Cargoのalias、継承に
関する保証は、この制限によって弱められない。理由は[`codegen_design.md`](../design/tools/codegen_design.md) §3.2を参照。

---

## 3. component と view

コンポーネントは **`component`(データ定義)** と **`view`(描画ロジック)** の2つの役割に分離する。Rustの `struct` と `impl` の関係に対応する概念的な区分であり、構文上は1つの`struct`定義の中に共存する(§2参照)。

| | component | view |
|---|---|---|
| 役割 | 状態(フィールド)の定義 | 状態→見た目の写像 |
| 対応するRust概念 | `struct Foo { ... }` | `impl Foo { fn view(&self) -> Rc<dyn UIElementExt> }` |
| 書く内容 | 型・制約・初期値のみ | `if`/`for`/`match`による要素ツリーの組み立て |
| 変更頻度 | 低い(型は安定) | 高い(レイアウト調整で頻繁に変わる) |

**`body: view! { .. }` フィールドを持つcomponentは、必ず`inherits`(次項)で何らかのbaseを指定する。** これは単なる制限ではなく、`view!`の中身の書き込み先そのものがbaseに依存するためである——`view!`のトップレベルの属性設定(`padding: padding`のような`key: value`行)はbaseが持つ同名フィールドへの設定・バインディングであり、属性名を書かない裸のネスト子要素は、baseの**実効**`#[content(field_name)]` metadataが指定するフィールドへ入る。フィールドの型がscalarならちょうど一つの子が設定され、collectionなら記述順に追加される。`Control`を継承するcomponentのvisual chromeは`body`ではなく`template: template_view!(|alias: Self| { ... })`で宣言する。`template_view!`本体にはこのトップレベル属性設定を書けず(視覚ツリーのみ)、Control自身の設定(`tab_stop`・`on_*`・`#[shortcut]`等)は`template:`と並べた、トップレベル設定だけの`body: view! { .. }`に書く([`control_template_spec.md`](control_template_spec.md) §2)。テンプレートのrootは公開`children` collectionには現れない。一方、`template`のuse-siteで書かれた裸の子要素は、baseの**実効**`#[content(field_name)]` metadataが指定するフィールドへ入る。`inherits`で指定するbaseが無ければ、このどちらにも書き込み先が存在しない。したがってbase無しで自分自身の視覚ツリーを一から組み立てるcomponentは現状サポートされない——`view`を持つcomponentは常に何らかの合成可能なbase(`VerticalLayout`/`HorizontalLayout`等、または他のユーザー定義component)の上に構築する。子要素を並べたいだけの単純なcomponentは、`inherits VerticalLayout`/`inherits HorizontalLayout`(次項の2番目のケース、シェイプ合成)を使うのが最も基本的な書き方になる——この場合`view`の中身がそのままそのレイアウトの子要素になるため、ラッパー要素を書く必要もない。`view!`/`template_view!`を持たないcomponent(データ定義のみ、§4参照)にはこの制約はない。

```rust
#[elwindui::component(inherits VerticalLayout)]
struct VolumeControl {
    #[param(default = Orientation::Horizontal)]
    orientation: Orientation,

    #[prop(default = 50.0)]
    volume: f32,

    #[computed(expr = volume.to_string() + "%")]
    label: String,

    body: view! {
        match orientation {
            Orientation::Horizontal => {
                HorizontalLayout { Slider { value <=> volume }, TextBlock { text: label } }
            }
            Orientation::Vertical => {
                VerticalLayout { Slider { value <=> volume }, TextBlock { text: label } }
            }
        }
    }
}

#[elwindui::component]
impl VolumeControl {}
```

- デフォルト値・算出式は`#[prop(default = expr)]`/`#[computed(expr = expr)]`/`#[attached(default = expr)]`のように対応する属性の名前付き引数として渡す。ViewModelの`#[observable(default = expr)]`/`#[computed(expr = expr)]`も同じ表記を使う
- `#[param]`も`#[param(default = expr)]`でデフォルト値を持てる。ただし静的評価式だけを許可し、リアクティブなフィールド参照は拒否する(§4参照)
- 同じcomponentの`#[prop]`/`#[computed]`フィールドは`view`から裸の識別子で参照でき、依存値の変更時に該当する算出値とviewだけが再同期される。依存fieldは通常の式として直接参照するか、`format!("{volume}%")`のような`format!`/`format_args!`のインラインキャプチャ(Rustの`{field}`記法)として参照する——どちらも依存として追跡される。`volume.to_string() + "%"`のようにfield参照が通常の式として現れる形も引き続き使える。それ以外の(`format!`/`format_args!`ではない)任意のmacro token内だけに隠れた参照は、依然として依存として扱われない
- フィールドの値は、何か所に、どの順序で渡してもよい(Issue #464)。渡すときは値を複製する(`Clone`)ので、`Card { vm: vm }`の後で`vm.label`を読むことも、もう一度`vm`を渡すこともできる。
- `Option<String>`型の入力には、文字列も、自分の`Option<String>`型のフィールドも渡せる(Issue #464)。文字列は`Some(..)`になり、`Option<String>`はそのまま渡る。`to_string()`で文字列になる値(`LazyLock<String>`、自分で`to_string`を定義した型など)も文字列として渡せる。
- `if`の条件には、fieldの参照のほか、比較式や論理式も書ける(§5「条件分岐」)。`match`の対象はfieldの参照だけを受け付ける

**呼び出し側:**

`view!`の中では`Card { title: "売上", value: 12000 }`というDSL要素構築の糖衣構文を使えるが、
`view!`の外にある通常のRustコード(例えば`main`関数)では`elwindui::new!(Card(...))`を使う。
生成された`Card`は普通のRust structであり、フィールド自体が`pub`公開されるとは限らないため、公開
constructor shapeを名前付きで利用する:

```rust
#[elwindui::component(inherits VerticalLayout)]
struct Card {
    #[param]
    title: String,
    #[param]
    value: i32,

    body: view! {
        TextBlock { text: title }
        TextBlock { text: format!("{}", value) }
    }
}

#[elwindui::component]
impl Card {}

let sales_card = elwindui::new!(Card(
    value: 12000,
    title: "売上".to_string(),
));
```

- インスタンス命名は専用記号を使わず、Rustの `let` 束縛をそのまま使う
- `view!`の**中**からは、DSL要素構築の糖衣構文で書ける

```rust
#[elwindui::component(inherits VerticalLayout)]
struct Dashboard {
    #[prop]
    title: String,
    #[prop]
    value: i32,

    body: view! {
        Card { title: title, value: value }
    }
}

#[elwindui::component]
impl Dashboard {}
```

### `inherits`:クラス継承

`#[elwindui::component(inherits Base)] struct Name { ... }` は `Base` を4通りに解決する(単なる構造的契約ではなく、`Control → ContentControl → Button`のように連鎖する実継承):

1. **`Base`が`NativeControl`マーカー** — 純粋なカテゴリタグ(フィールド継承なし)。ネイティブ実装を持つ末端要素(`Button`等)であることを示すのみ。
2. **`Base`が`view`を持たないプリミティブ形状ファミリー**(例:`Control`/`Rectangle`)、または**`Base`自身が既にシェイプ合成されているDSLコンポーネント**、または**`Base`が`view`を持たないネイティブ実装のホスト**(例:`Window`/`TrayIcon`) — `Base`の`#[param]`/propフィールドを**再宣言なしに自動継承**し、さらに`Name`自身の`view`の中身は**常に暗黙に`Base`自身の属性・子要素**になる(ラッパー要素は書かない——`Base { ... }`という入れ子は書かず、`Base`の属性・子要素を`view`の`{}`直下にそのまま書く)。シェイプ合成/ホスト合成(`docs/specs/ui_spec.md`参照)。
3. **`Base`が自前の通常`body`を持つ論理コンポーネント**(builtinでもユーザー定義でも) — フィールドと通常のcomponent compositionを既存の継承規則に従って扱う。Control-derived componentの既定の視覚ツリーはこの暗黙継承では作らず、`template: template_view!(|alias: Self| { ... })`で型付き`ControlTemplate<Self>`を明示する。基底型のControlTemplateを派生型へ共変変換したり、基底型Environment slotを派生型へ自動適用したりしない。
4. **`Base`がネイティブ実装のみの末端要素**(例:`Button`) — 継承不可。生成されるRustコードを持たないため、委譲先が存在しない。

`Base`の書き方は、それが組み込み(builtin)かユーザー定義かで異なる:組み込みは裸の名前(`inherits Control`/`inherits ContentControl`のように)、ユーザー定義コンポーネントはクレートルート起点の完全修飾パス(`inherits crate::ui::LabeledPanel`)で書く。これは`#[elwindui_macros::class]`の`inherits = ..`引数が同一クレート内でも常に完全修飾パスを要求するのと同じ理由による(`docs/specs/macro_class_spec.md`§3、理由は[`class_macro_design.md`](../design/tools/class_macro_design.md)参照)。ユーザー定義の`Base`を裸名で書くと静的エラーになる。あわせて、`Base`を公開するモジュールは名前を列挙した再エクスポートではなく、必ずグロブ再エクスポート(`pub use some_module::*;`)にすること。名前を列挙した再エクスポートでは継承できない。`Name`には、`Base`やその祖先と同じ名前を付けられない(`struct Card`は、別crateの`liba::Card`も継承できない)。`Base`と同じ名前と、循環する継承は静的エラーになる。

組み込みと同じ名前(`struct Grid`)は付けられる。`view!`の中と`inherits`の裸の`Grid`は、そのコンポーネント自身の`view!`の中でも組み込みを指し、そのコンポーネントはパス(`crate::ui::Grid`)で書く。`new!`の裸の`Grid`は、自分のcrateに同じ名前のコンポーネントがあればそれを、なければ組み込みを指す。

別crateの`Base`も、crateの名前から書く(`liba::Card`)。`use liba as l;`の別名で`l::Card`と書いたコンポーネントは、`l`が見える場所でしか`view!`の要素に使えない。

別crateのコンポーネントを使うcrateは、そのコンポーネントが直接・間接に継承するユーザー定義コンポーネントのcrateにも、同じ名前で依存する必要がある(`libb::Card`が`liba::Panel`を継承するなら、`libb::Card`を使うcrateの`Cargo.toml`に`liba`も書く)。

`new!`と`view!`の要素では、自分のcrateの型を、crate rootの`extern crate self as me;`で付けた別名からも書ける(`me::ui::Card`)。`use crate as me;`の別名は使えない。この別名と同じ名前は、どのモジュールでも、`extern crate`に付けた`#[cfg]`が外れる構成でも、別のcrateを指す名前として使ってはならない。`inherits`の`Base`が自分のcrateの型なら、別名ではなく`crate::`から書く。

```rust
#[elwindui::component(inherits Control)]
struct ContentWrapper {
    #[prop]
    label: String,
    // padding は Control から自動的に継承される — 再宣言不要、self.padding() がそのまま使える

    template: template_view!(|control: Self| {
        Grid {
            padding: padding
            TextBlock { text: label }
        }
    })
}

#[elwindui::component]
impl ContentWrapper {}
```

ここで`Control`は`elwindui::ui::Control`(ビルトイン、裸名で参照)である。`template_view!(|control: ContentWrapper| { ... })`のようにtargetをヘッダーへ明記した結果は`ControlTemplate<ContentWrapper>`として型付けされ、インスタンスごとの`template`プロパティにはならない。caller側で`ContentWrapper { TextBlock { ... } }`のように書いたbare childは、templateとは独立した実効`#[content(...)]`へlowerされる。template-enabled componentの既定templateはmount時には構築されず、mount後の最初の明示的な`apply_template()`または参加する`measure()`で初めて選択・構築される。選択前のEnvironment変更はその最初の適用から参照され、適用後の変更は再テンプレート化しない。

`Control`派生componentのvisual chromeは`body: view!`ではなく`template: template_view!`で宣言する。これは型レベルの既定templateである。EnvironmentContextの`set_control_template::<ContentWrapper>(...)`でmount前または最初の適用前にoverrideを指定でき、lookupは対象型に対して完全一致する。`ContentPresenter`をtemplate内に静的に1つ置いた場合だけ、callerのlogical contentがそのvisual subtreeへpresentされる。`on_mount`はtemplate rootの実体化を保証せず、実体化後の処理は通常の`#[overridable]`/`#[overrides]`による`on_apply_template`で記述する。

継承したフィールドは、派生component自身の`view`のroot要素が**同名の属性へ裸の同名で転送**している場合(例:rootの`padding: padding`)のみ、派生側の実効フィールド(＝コンストラクタ引数)になる。これは従来どおりのコンストラクタ転送であり、このABIは変わらない。リテラル値で上書きしている場合(例:`Rectangle { fill: "#3a3a3c" }`)や、そもそも参照していない場合は、その基底フィールドは派生側の公開APIには現れない。root要素の同名転送以外の位置(他の要素の属性値・式・イベントハンドラ・ライフサイクルフック)での裸参照は、次段落の継承フィールドアクセスであり、派生側のコンストラクタ引数を増やさない。

**基底の必須入力の自動転送(Issue #166)。** 基底が既定値を持たない必須の`#[param]`/`#[bindable]`(基底のコンストラクタ引数)を持つ場合、自前の`view`を持つ派生componentでも、`view`を持たない派生componentと同じ規則で扱う。

- 派生の`view`のroot要素がその属性を設定していなければ、自動的に派生のコンストラクタ引数になる(rootへ`title: title`と書いたのと同じ同名転送)。引数の順序は、基底のコンストラクタの順序の引数が先、派生自身の引数が後である。多段継承でも同じで、`Base -> Middle -> Derived`では`Base`の必須入力、`Middle`の必須入力、`Derived`の必須入力の順になる。
- 派生の`view`のroot要素がその属性に値を設定していれば(例:`title: "fixed"`)、その値で基底を構築し、派生のコンストラクタ引数にはしない。
- `title: title`のように明示的に同名転送しても、引数は1つだけである(自動転送と同じ)。
- 転送した入力は基底だけが保持する。派生componentはそのgetter・`{Derived}Property`のvariant・格納領域を生成せず、派生の`view`から裸の名前で読むと基底の値になる(次段落の継承フィールドアクセス)。転送した`#[bindable]`の変更は、基底の`view`には基底の購読で、それを読む派生の`view`には派生自身の購読で届く(次段落)。
- 必須入力の型が`Option<T>`のときも、値をそのまま転送する。
- 基底が別クレートの生成componentでも同じである。派生側でトレイトのimportや型の記述は不要で、引数の型は基底側で宣言した型になる。その派生componentを同じクレート内でさらに継承したり、別のcomponentの`view`から構築したりしてもよい。
- 派生の`view`のroot要素が基底の通常`#[prop]`や既定値付き`#[param]`に値を設定した場合(例:`flag: true`)、その値は基底を構築した直後に初期値として設定される。基底が同一クレートでも別クレートでも同じであり、その`#[prop]`/`#[param]`を宣言したのが中間の祖先より上の祖先(`Base -> Middle -> Derived`の`Base`で、`Middle`の`view`がそのフィールドを参照しない場合)でも同じである。値に派生自身のコンストラクタ引数を使っても(`payload: source`)、派生はその引数を保持したままである(値は複製して設定する)。同じroot要素に書いたbuiltinの属性(基底が合成する`VerticalLayout`の`spacing`、`UIElement`の`margin`など)も、何段上の基底であっても同じく構築直後に設定される。既定値付き`#[param]`への値はコンストラクタ引数と同じく宣言型に変換される(`Option<String>`へ`"x"`なら`Some("x".to_string())`)。semantic brushの値(`background: BrushStyle::Primary`など)は、派生componentがmountされた環境(`EnvironmentScope`を含む)で解決される。
- 必須入力の型がcomponentより非公開でも、そのcomponentはコンパイルでき、同一クレート内の派生へは自動転送できる。別クレートの派生は、派生側から名前を参照できない型の入力を継承できない。

`template`(既定テンプレート)を持つ派生componentも同じ規則に従う(Issue #462)。`body:`の設定が基底の必須入力に値を与えればその値で構築し、与えなければ派生のコンストラクタ引数になる。

**rootから基底へ渡す値(Issue #462)。** `view`のrootと、テンプレートを持つcomponentの`body:`が基底のpropertyへ渡す値は、基底がmountされる前に届く。基底の`view`・`on_mount`・最初の`on_update`より前から、渡した値が読める。`#[id]`を付けた子要素を読む値だけは、子要素を作った後に届く。

- 同じpropertyの初期値を複数の場所が与えたときは、外側が優先される。使用箇所、最も派生したclass、途中のclass、基底の順である。属性を書いた順序は関係しない。その後、内側の値が読むフィールドが変わると、その値を設定し直し、外側が与えた初期値を置き換える。テーマの変更は、外側が与えた値を置き換えない。外側が与えたbrushは、テーマの変更のたびに設定するので、内側の後の変更で置き換わっていても外側のbrushに戻る。
- viewを作っている間に、値の元(viewmodel、store、フィールドなど)が子の`on_mount`などで変わったときも、mountが終わるまでに、その値を読むすべての場所へ届く。この変更も「その後の変更」なので、変わった値を読む内側の値は、外側が与えた初期値を置き換える。
- 内側の値と外側の値が同じ元を読み、一つの変更で両方が変わるとき、どちらが残るかは規定しない。
- `if`・`match`・`for`が後から作る子が、`on_mount`などで同じviewの読む値を変えたときも、その変更を起こした書き込みが戻るまでに、viewは最新の値になる。表示するたびに表示の条件を変え続け、いつまでも落ち着かないviewは、panicで知らせる。
- 派生自身の既定値付き`#[param]`・`#[prop]`を読む値は、使用箇所や`elwindui::new!`で与えた値で計算する。与えなければ既定値で計算する。
- `#[environment(..)]`のフィールドとsemantic brushの役割は、mount時のEnvironmentで解決した値になる。テンプレートを持つcomponentの`once!`も同じである。
- 派生自身の`Option<T>`型のフィールドは、`Option<T>`型の既定値付き`#[param]`へそのまま渡る。`T`型のフィールドは`Some(..)`として渡る。使用箇所でも同じである。
- 基底の既定値付き`#[param]`は固定なので、最初の値だけを受け取る。後から変わる値はコンパイルエラーになる。最初の値だけでよいときは`once!(..)`と書く。
- 基底の**必須**の`#[param]`は基底の構築に使うので、まだ決まっていない値を渡せない。派生自身の既定値付き`#[param]`・`#[prop]`、`#[state]`、`#[environment(..)]`のフィールドを読む値は、`once!`の有無にかかわらずコンパイルエラーになる。必須の`#[param]`と`#[bindable]`は、後から変わる値(`vm: main.sub`など)にも追従しないので、これもコンパイルエラーになる。最初の値だけでよいときは`once!(..)`と書く。基底が別クレートでも同じである。リテラル、定数、派生自身の必須`#[param]`は渡せる。
- 途中のclassがすでに値を渡した必須入力を、さらに派生したcomponentや使用箇所が設定すると、コンパイルエラーになる。

**祖先が宣言したフィールドへの派生`view`からのアクセス(Issue #166)。** 自前の`view`を持つ派生componentは、祖先(ユーザー定義component・builtinのいずれも、同一クレートでも別クレートでもよい)が宣言した公開フィールドを、`view`の属性値・`format!`等の式・イベントハンドラ本体・ライフサイクルフックの中から**裸の名前のまま**読み書きできる。

- 読み取り(`TextBlock { text: heading }`、`format!("{heading}")`)は、そのフィールドを**宣言した祖先**のgetterで行われる。書き込み(`heading = value`、`count += 1`のような複合代入を含む)は宣言した祖先のsetterで行われ、値の格納先・型付き通知(`{Declarer}Property`)は宣言した祖先の1か所だけにある。派生componentはそのフィールドのgetter/setter・`{Derived}Property`のvariant・コンストラクタ引数・格納領域を生成しない(前段落のroot同名転送だけは従来どおりコンストラクタ引数になる)(継承フィールドのアクセサは常に宣言元の1経路で、`E0034`の曖昧さは生じない)。多段継承(`Base -> Middle -> Derived`)でも同じである。
- 祖先のフィールドが変更されると(派生側からの代入でも、祖先・外部からのsetter呼び出しでも)、派生`view`のそのフィールドに依存する箇所が再同期される。
- 祖先の`#[bindable]`は、派生の`view`から自分の`#[bindable]`と同じように読める(Issue #464)。`vm.label`のようなowner path(§9)を、属性値、`format!`、`if`/`match`/`for`、TwoWayに書け、変更に追従する。`#[bindable]`を宣言した祖先が何段上でも、別クレートでも、途中のclassがその入力を設定していても同じである。イベントのclosure(`for`の行の中を含む)と、`view`に書いたdeferred view(`context_popup: view! { .. }`など)からも読める。deferred viewは、別クレートの祖先が宣言した`#[prop]`なども、`view`と同じく裸の名前で読み書きできる。派生componentの購読は、派生componentのunmountで終わる。派生が同じ名前のフィールドを宣言したとき、または`for`のitemが同じ名前のときは、そちらを読む。
- 祖先の`#[state]`は§4のとおり宣言したcomponent専用であり、継承されない。派生側から裸の名前で参照しても祖先のフィールドとしては解決されず、通常のRustの未解決名としてコンパイルエラーになる。
- 存在しない名前・書き込めないフィールドへの代入は、派生側の使用箇所でのコンパイルエラーになる。祖先のどれも宣言していない裸の名前は、ローカル変数・定数・関数など通常のRustの名前として扱われる。
- DSL作者がUFCS・トレイトのimport・名前の変更などの回避策を書く必要はない。宣言元が別クレートでも、派生側で`use ..Ext as _`等の生成トレイトのimportは不要である。
- 祖先のフィールドに依存する動的領域(`if`/`match`/`for`)も、そのフィールドの変更時にだけ再評価される。動的領域は派生`view`のroot直下に直接書いてもよい。
- 派生`view`のroot直下の子(静的な子・動的領域とも)は、基底の`view`が置いた子の後ろに、記述した順で並ぶ(さらに派生したcomponentの子はその後ろ)。
- 基底の`view`は、派生componentに埋め込まれても単体のときと同じく動作する(自分のプロパティへの依存の再同期・動的領域・イベントハンドラ・`#[bindable]`/Environment/semantic brushの購読・lifecycle hook)。lifecycle hookの順序は§3「Lifecycle hooks」を参照。
- `inherits`した基底のUI要素そのものになるcomponent(継承による合成)では、子要素に保存されたイベントハンドラや購読はcomponent自身を延命しない。最後の強参照が無くなれば、明示的なunmountの有無にかかわらず解放される。`Window`を継承するcomponent(ホスト合成)も同じで、表示中はアプリケーションのWindow管理が保持し、`close()`後は子要素に保存されたイベントハンドラが残っていても解放される(残ったハンドラは何もしない)。
- `view`を持たずにlayout builtin(`VerticalLayout`/`HorizontalLayout`/`Grid`)を直接継承するcomponentは、空の`body`を持つcomponentと同じくそのlayoutを合成したUI要素になり、さらに継承の基底として使える(派生側はそのプロパティ・子要素の格納先・動的領域を引き継ぐ)。

**メソッド継承とオーバーライド**。

メソッド本体は`struct`定義には置けないので、`#[elwindui_macros::class]`と同じ**`struct`/`impl`ペア**(`docs/specs/macro_class_spec.md`§2)の形を取る。属性名も`#[class]`と揃え、`#[overridable]`(オーバーライド可能な宣言)と`#[overrides]`(上書き)を使う:

```rust
#[elwindui::component]
struct Control {
    // フィールド宣言
}

#[elwindui::component]
impl Control {
    #[overridable]
    fn label(&self) -> String {
        "control".to_string()
    }
}

#[elwindui::component(inherits Control)]
struct ContentControl {
    // フィールド宣言
}

#[elwindui::component]
impl ContentControl {
    #[overrides]
    fn label(&self) -> String {
        format!("{}!", base::label())
    }
}
```

- `#[overridable] fn name(&self, ...) -> T { ... }` — 派生componentがオーバーライド可能なメソッドを宣言する
- `#[overrides] fn name(...) { ... }` — 基底の同名`#[overridable]`メソッドと同じシグネチャで上書きする(シグネチャ不一致は静的エラー)
- `base::name(...)` — オーバーライドした本体から基底実装を呼び出す。同じ書き方で`on_mount`/`on_unmount`(`docs/design/runtime/ui_tree_design.md`)内から基底のライフサイクルフックを呼ぶこともできる
- `#[overrides]`したメソッドは、さらに派生したcomponentでも`#[overrides]`できる。`base::name(...)`はいつも直接の`inherits`先の実装を呼ぶ(Issue #468)
- `base::name(...)`の`name`は、呼び出しを書いたメソッドと同じ名前でなくてよい。自分が上書きしていないメソッドも呼べる。本体を派生componentが継承しても、その本体を書いたcomponentの`inherits`先の実装を呼ぶ
- 本体の`self.name(...)`は、もっとも派生した上書きを呼ぶ。ただし、基底が別crateにあるときは、基底のcrateで書いた本体の`self.name(...)`は基底のcrateの実装を呼び、派生側の上書きには届かない
- `impl`側の`#[elwindui::component]`は**引数なし**で書く。`#[class]`と同じく、対応する`struct`が同一ソース上で先に宣言されている必要がある
- **`impl`ブロックはメソッドが無くても必須**。型を生成するのは`impl`側であり、`struct`側は宣言を登録するだけである(`#[class]`が`struct`側で引数を保存し`impl`側で生成するのと同じ分担)。メソッドを持たないコンポーネントも`#[elwindui::component] impl Name {}`を書く
- `fn`には`#[overridable]`か`#[overrides]`のいずれかが必須。`&self`レシーバ・プレーンな識別子引数のみで、ジェネリクス・`where`句・`async`/`unsafe`・トレイト`impl`は受け付けない(通常の`impl`ブロックに書く)
- `#[elwindui_macros::class]`(ビルトインのRustクラス階層マクロ、`docs/specs/macro_class_spec.md`§5)にも同じ`#[overridable]`/`#[overrides]`があり、属性名と意味論は共通である。componentで宣言したoverrideは、`Rc<dyn UIElementExt>`経由の呼び出しにも反映される

`#[computed]`フィールドも同様に、基底の同名フィールドを`#[overrides]`なしで再宣言するとエラーになり、`#[overrides]`を付けると上書きとして扱われる(型は基底と一致していなければならない)。上書きするのは計算の式だけで、値の格納先・getter・通知は宣言した祖先のものを使う(Issue #468)。派生側の式は、派生側と祖先の両方のフィールドを読める。

`view`もテンプレートも持たないcomponentは、同じく`view`を持たない利用者のcomponentを継承でき、メソッドの上書きと`base::`を使える(Issue #468)。

### 手書きストレージを持つcomponent(PR #312、Implementation Contract v3)

属性は`#[component(..)]`の一つだけである。生成されたストレージを持つcomponent(宣言的component)か、手書きのRustストレージを持つcomponentかは、ソースの形から決まる。`manual`のようなモード指定はない(未知の引数としてエラーになる)。

- 次のいずれかに当たる型は手書きストレージを持つ。元のRustフィールド(`Cell`・`RefCell`・ネイティブhandleなど)はそのまま残る。
  - (i) structの段に`#[class]`の形の属性(`#[prop(name: Type)]`・`#[text_style]`・`#[fixed(..)]`・`#[constructor_inputs(..)]`)がある。
  - (ii) `view!`/`template_view!`フィールドもフィールドのDSL属性もなく、companion `impl`に`fn construct(..) -> Self`がある。これは`impl`を読んだ時点で決まる。
- それ以外は従来どおり宣言的componentである(viewを持たず無属性フィールドだけのstructと空の`impl`も、従来どおり宣言的)。
- 引数は`inherits Path`(`=`なし)、`abstract_class`、`sealed`。
- **削除済み(Issue #313)**: `trait_only`・`struct_only`・`abi_props`・`no_ancestor_forward`を指定するとcompile-time errorになり、そのerrorは指定されたmode名を示す。`trait`項目に`#[component]`を付けてもエラーになる。native builtinはCoreの単一concrete Component(手書きストレージ+backend Peer)で、公開型・`view!`/`new!`・継承経路は変わらない。詳細は[`macro_class_spec.md`](macro_class_spec.md) §2を参照する。
- 手書きストレージの形と宣言的componentの形(`view!`フィールド、フィールドのDSL属性)を混ぜるとエラーになる。
- `construct`はcompanion `impl`の無属性の関連関数で、仮想メソッドではない。`self`レシーバ・`async`・`unsafe`・ジェネリクス・`Self`以外の戻り値・重複・`#[overridable]`/`#[overrides]`はエラーになる。手書きストレージのcomponentでは、`impl`に`#[class]`と同じメソッド(無属性のメソッド、`#[inherent]`、`#[overridable]`/`#[overrides]`、`on_constructed`)を書ける。
- 宣言的componentも`construct`を書ける。生成されるストレージの初期化は`Self::__elwindui_generated_construct(__self_weak, <コンストラクタ入力>)`になり、`construct`はそれを呼んで`Self`を作る。`construct`の引数は、componentのコンストラクタ入力(基底の必須入力が先、自分の必須入力が後)と同じ名前・同じ順でなければならない。
- 手書きストレージのcomponentの公開コンストラクタ入力は、`#[constructor_inputs(a, b, ..)]`に列挙した`construct`の引数だけである(名前と順が一致しなければエラー)。引数のない`construct`は入力なしで公開構築できる。`#[constructor_inputs]`なしで引数を取る`construct`(ネイティブhandleを受け取る`NativeControl::construct(handle)`など)は内部専用で、`new!`やviewからは構築できない。抽象classも同様である。手書きのRustから`Base::construct(handle)`を呼ぶのは従来どおりできる。
- 手書きストレージのcomponentは生成componentの間に置ける(生成componentがそれを継承する、それが生成componentを継承する。同一crateでも別crateでもよい)。viewからはqualified path(`crate::Name { .. }`)で構築できる。基底の必須入力は`#[constructor_inputs]`に列挙すれば、派生へ自動転送される。

### ライフサイクルhook（Lifecycle hooks）

`view!`本体のroot要素より前に、component lifecycleへ対応するhookを書ける。

```rust
body: view! {
    on_mount: { load_document(); }
    on_update(content): { mark_unsaved(); }
    on_unmount: { save_draft(); }

    Window { }
}
```

- `on_mount`はcomponentがUI treeへ初めて接続された直後に一度だけ実行する
- `on_unmount`はcomponentがUI treeから切り離される直前に一度だけ実行する
- `on_update(field, ...)`は列挙した`#[prop]`または`#[computed]`のいずれかが変更された後に実行する。ここで列挙するselectorは`label`/`source`のような**非修飾のfield名**であり、`on_update(alias.label)`のようなparent alias付きpathは書かない(値の参照やsetterをbody内で行う場合だけ`alias.label`を使う)
- 引数なしの`on_update`は任意の`#[prop]`変更を監視する
- 初期構築時の値設定は`on_update`として数えない
- hookは通常のRust blockであり、副作用を実行できる
- 基底がユーザー定義(生成)componentの場合、基底の`on_mount`/`on_update`/`on_unmount`は派生componentに埋め込まれても基底自身のhookとして自動で一度ずつ実行される。`on_mount`は基底から派生の順、`on_unmount`は派生から基底の順である。このため派生側で`base::on_mount()`/`base::on_unmount()`を書くと二重実行になり、コンパイルエラーになる。対象はhook本体(マクロ引数内を含む)での`base::on_mount(..)`/`base::on_unmount(..)`という実際の呼び出しのみで、文字列リテラル中の記述や`database::on_mount()`のような別パスは対象外
- `#[param]`はhook内でも再代入できない

attach/detach、subscription、backend resourceの内部順序は
[`ui_tree_design.md`](../design/runtime/ui_tree_design.md)を参照する。

### `viewmodel`と`store`:宣言構文

`viewmodel`と`store`は、`component`とは別のアイテム種別で、実Rustの属性マクロを`mod`に付けて宣言する。`mod`内に`struct`(必須、1つ)と`impl`(任意、1つ)を書く:

```rust
#[elwindui::viewmodel]
mod counter_vm {
    pub struct Counter {
        #[observable(default = 0i32)]
        count: i32,

        #[computed(expr = count * 2)]
        doubled: i32,

        #[async_computed(expr = fetch_remote_total(count))]
        remote_total: i64,
    }

    impl Counter {
        fn increment(&self) { count = count + 1; }
    }
}

#[elwindui::store]
mod counter_store {
    pub struct CounterStore {
        #[observable(default = 0i32)]
        count: i32,
    }

    impl CounterStore {
        fn increment(&self) { count = count + 1; }
    }
}
```

`store`は`viewmodel`と同一のフィールド文法を再利用する:

- `#[observable(default = expr)]`:実行時に読み書き可能な状態。setterは変更後に型付き`PropertyChanged`(§9参照)を発火する。
- `#[computed(expr = expr)]`:`component`の`#[computed]`と同じ意味——依存する`#[observable]`/`#[computed]`フィールドの変化に同期的に追従する読み取り専用の算出値。依存先には`#[async_computed]`フィールドも含まれ、その値が`Ready`/`Failed`に変わった時点で同じように再計算される。
- `#[async_computed(expr = expr)]`:`expr`は`Result<T, E>`(`E: std::fmt::Display`)を返す非同期式で、依存フィールドが変化するたびにUIスレッド上で再実行される。生成されるgetterの戻り値型は宣言した値型`T`ではなく`elwindui::core::reactive::AsyncComputed<T>`(`Loading`/`Ready(T)`/`Failed(String)`)——フィールド宣言自体は`T`のままでよい。再実行中は前回の値を保ち(`Loading`には戻らない)、完了した時点で値が変わり、それに依存する算出値も更新される。再実行すると実行中だった古い処理の結果は捨てられるが、処理自体はキャンセルされない(内部方式は`docs/design/runtime/state_management_design.md`「Async work」参照)。`viewmodel`/`store`以外への付与は§13ルール20により拒否される。
- `impl`ブロック内の`fn`/`async fn`はそのままaction(§13で別途言及)として自動検出され、追加の属性は不要。

**`store`固有の性質——プロセス全体のシングルトン**: `store`型のインスタンスは`component`が保持する`viewmodel`(`#[bindable]`)とは異なり、どのcomponentにも所有されない。`TypeName::instance() -> Rc<TypeName>`が、初回呼び出し時に遅延構築される共有インスタンスを返す(`docs/design/runtime/state_management_design.md`「Stores」参照)。`view!`内からは所有フィールドを介さず、**`TypeName::instance().field`**(正準リアクティブ参照)で直接参照する:

```rust
body: view! {
    TextBlock { text: format!("{}", CounterStore::instance().count) }
    Slider { value <=> CounterStore::instance().count }
    Button { on_click: || CounterStore::instance().increment() }
}
```

- `TypeName`は通常のRustの型パス(`use`・alias・`crate::`/外部crateパスを含む)であり、型名の大文字判定や短縮名でstoreとみなすことはない。DSLが`instance()`を特別扱いするのは「型パス`::instance()`の直後に`.field`が続く」形だけで、任意の関数呼び出し(`foo().count`、`X::new().count`)をリアクティブownerとして扱うことはない。
- `#[elwindui::store]`型以外を指定すると、`elwindui::core::reactive::StoreInstance`未実装のコンパイルエラーになる。
- `instance()`はプロセス全体で同一の`Rc`を返す(singleton identityは差し替えられない)ため、`view!`側の購読はcomponent(または動的領域)の生存期間中固定である。storeはcomponentを強参照しない。
- 通常のRustコード(action、`on_click`等のclosure)では従来通り`TypeName::instance().field()`/`set_field(..)`/actionメソッドを呼ぶ。closure本体はリアクティブ参照の対象ではない。
- 旧記法`TypeName.field`(型名に対するドットアクセス)は採用しない。

このパスは§13ルール12(参照先フィールドの存在検証)・ルール13(`#[param]`側からの直接参照の禁止)の対象になる。データバインディング上の扱いは§9を参照。

---

## 4. componentフィールドの種類(param/prop/state/computed)

component の各フィールドには、実体化時に固定されるか実行時に変更できるか・値がどこから来るかを表すアトリビュートを付けられる。**アトリビュートを何も付けなければ既定で`#[prop]`(実行時に読み書き可能)になる**——`#[prop]`は明示的に書いてもよいが、省略時のデフォルトでもある。

| | `#[param]` | `#[prop]`(既定) | `#[state]` | `#[computed]` |
|---|---|---|---|---|
| 変更可能性 | 実体化時のみ、以後イミュータブル | 実行時いつでも変更可 | 実行時いつでも変更可(component自身のロジックから) | 不可——依存フィールドの変化に応じて自動再計算される読み取り専用値 |
| 使える式 | 静的評価式のみ(リテラル・他paramの参照・純粋関数・`env::*`・`cfg!(..)`) | 静的評価式に加え、他prop/state/computed/bindable ownerを参照するリアクティブ式 | `default`は静的評価式のみ(初期値)。以後の値は`view`/イベントハンドラからの代入で決まる | `#[computed(expr = ...)]`の式(依存する他フィールドへの参照を含む) |
| 主な用途 | 構造分岐(`if`/`for`の条件)、レイアウト決定 | 表示内容・状態の動的更新 | componentが内部だけで使う非公開の状態(外部の構築引数・公開APIには現れない、§9参照) | 他フィールドから導出される算出値(例:合計金額、書式化した文字列) |
| 実行時アクセス | `instance.field()`(getterのみ。代入相当の操作はコンパイルエラー) | `instance.field()`/`instance.set_field(value)`(後述) | component内部の`self.field()`/`self.set_field(value)` | `instance.field()`(getterのみ) |

フィールドのgetter/setterは`inherits`した基底classのメソッドと同じ名前にできない(§13の検証項目40)。

### `#[param]`:実体化時に固定

`#[param]`フィールドの初期化式には**静的評価式**のみを書ける。初期化式を持たない
`#[param]`は`new!`で必ず名前付き値を渡すrequired inputになる。`#[param(default = expr)]`は
名前付き値を省略できるoptional inputで、`expr`が定義側の初期値になる。いずれも構築後は固定され、
通常の公開setterは生成されない。

**許可される要素:**

- リテラル(数値・文字列・真偽値・配列)
- 四則演算・比較・三項演算子相当の `if` 式
- 組み込み純粋関数(`min`, `max`, `round` など)
- 同一コンポーネント内の他の `#[param]` フィールドへの参照
- `env::*`(動的定数、§8)と`cfg!(..)`

**禁止される要素:**

- リアクティブな`#[prop]`/`#[state]`/`#[bindable]`プロパティの参照
- prop(`#[param]`が付いていないフィールド)の参照
- 非純粋関数(`now()`, `random()` など)の直接呼び出し

### `#[prop]`(既定):実行時に読み書き可能

**`#[prop]`フィールドへのアクセスは、自動生成される`pub fn <field>(&self) -> T`(getter)/`pub fn set_<field>(&self, value: T)`(setter)を通じて行う**——フィールド自体は`struct`上に公開されず、この2メソッドが外部・内部を問わず唯一のアクセス経路になる。`#[prop]`はviewの有無やdefault値の有無に関わらずconstructor inputにはならず、初期値がない場合は`Default::default()`で初期化される。`new!`ではPropへ任意のnamed initial valueを渡せるが、これはmount前の初期格納であり、通常setterによるruntime mutationとは区別される。

Propのsetterは値を書き換えるだけでなく、そのcomponent専用の型付き通知(`{Component}Property`、viewmodelの`PropertyChanged`と同じ設計、§9参照)を発火し、依存する`view`の該当箇所・依存する`#[computed]`フィールドだけを再同期する。宣言型が`Option<T>`ならgetter/setterも`Option<T>`を受け取り、`Some`/`None`を含むstorage全体を扱う。`Option`を理由に`T`のsetterやconstructor parameterへ変換しない。

### `#[state]`:component専用の非公開状態

`#[state(default = expr)]`はcomponent専用の非公開リアクティブ状態。`default`は必須で、コンストラクタ引数・公開getter/setter・props APIには現れない——外部から与えることも読み取ることもできない、component自身の`view`/イベントハンドラの中だけで完結する状態を表す(§9のTwoWayバインディングの例`VolumeSlider`を参照)。runtime上のアクセス経路・再同期の仕組みは`#[prop]`と同じ(component専用の型付き通知経由)で、公開されるかどうかだけが異なる。

### `#[computed]`:算出値

`#[computed]` を付けたフィールドは依存する他フィールドの変化に応じて自動再評価される読み取り専用の算出値。外部からの代入は静的エラーとなる。

```rust
#[elwindui::component]
struct Cart {
    items: Vec<Item>,

    #[computed(expr = items.iter().map(|i| i.price * i.qty).sum())]
    total: f64,
}

#[elwindui::component]
impl Cart {}
```

### `#[bindable]`:viewmodelの保持

`#[bindable]`はcomponentがviewmodelを保持するための専用アトリビュートで、**指定できる型はviewmodel(`#[elwindui::viewmodel]`で定義された型)に限られる**——viewmodel以外の型を指定するとコンパイルエラーになる。実体化時に一度だけ固定される(以後差し替え不可)という点は`#[param]`と同様だが、`#[bindable]`自身が値を書き換えるわけではなく、保持しているviewmodelの中のフィールドが変化した際に依存する`view`部分が自動的に再同期される(§9参照)。

### `#[environment(name)]`:継承されるUI context値の参照

親から継承される型付きの `Environment` 値(`docs/specs/theme_environment_spec.md`参照)を読み取るためのフィールドアトリビュート。`name` は `#[elwindui::environment_key]`(同spec参照)で定義されたEnvironment Keyの名前か、フレームワーク組み込みのEnvironment Key名(下記)のいずれかを指す。

```rust
#[elwindui::component]
struct SettingsView {
    #[environment(locale)]
    locale: Locale,

    body: view! {
        TextBlock {
            text: format!("{}", locale.identifier())
        }
    }
}

#[elwindui::component]
impl SettingsView {}
```

`name`は次の2形式を取る(Issue #129):

- bare識別子(`locale`): 次の優先順位で解決される。
  1. 宣言元と**同一crate内**で先に宣言された`#[elwindui::environment_key(name = locale, ..)]`のKey(従来通り、ユーザー/ライブラリ定義)。
  2. 上記に該当がなければ、**フレームワーク組み込みのEnvironment Key**——`#[elwindui::environment_key]`宣言なしに常に解決可能な固定名の集合。現在の組み込みKeyは、Semantic Style Brush Key群(`primary`/`secondary`/`tertiary`/`foreground`/`background`/`window_background`/`tint`/`selection`/`separator`/`placeholder`/`link`、`Value = BrushStyle`、`theme_environment_spec.md`§7)と、`appearance`(`Value = Appearance`、既定値`Appearance::System`、`theme_environment_spec.md`§6a)と、`popup_dismiss`(`Value = Option<PopupDismissAction>`——Keyの既定値は`None`、`ContextMenuService::open_custom_popup`がpopup-scoped Environmentへ`Some(..)`を設定する。DSL管理経路（popup機構自体）はpopup scopeの外側で`Some(..)`を設定しない。低レベルの型付きRust API（`EnvironmentContext::set`）による明示的な上書きは制限されない——詳細は`theme_environment_spec.md`§2参照)。
  3. どちらにも該当しなければ、コンパイルエラー(13章ルール34)。
  - ユーザー定義Keyと組み込みKeyの名前が衝突した場合、ユーザー定義Keyが優先される(組み込みKeyへは決してフォールバックしない、フレームワーク自身が同名を再定義することはない)。
- 完全修飾クレートパス(`some_crate::locale`): 宣言元crateが`pub`にエクスポートしたKeyへ、**クレート境界を越えて**解決される。パスの先頭部分(最終セグメントを除く全体)は、呼び出し側で解決可能な任意のcrateパス(依存クレート名、`use`で導入したエイリアス、ネストしたモジュールパスなど)でよい——Key構造体自身がどのモジュールに置かれているかとは無関係である。組み込みKeyには完全修飾形式は存在しない(常にbare識別子でのみ参照する)。

**読み取り（read）専用の解決規則であることに注意**: 上記の bare識別子解決順序は `#[environment(name)]` フィールド(値の**読み取り**)専用であり、Environment値を**書き込む**DSL構文(`EnvironmentScope { key: value }`、5章、および `#[elwindui::theme]`、`docs/specs/theme_environment_spec.md`§3/§4)の優先順位は次の2段階のみである。

1. 宣言元と同一crate内で先に宣言された`#[elwindui::environment_key(name = ..)]`のKey(read側と同じ、ユーザー定義Keyは常に書き込み可能)。
2. Semantic Style Brush Key群(`theme_environment_spec.md`§7)と`appearance`(同spec§6a)。

**`popup_dismiss` はこの書き込み側の解決には含まれない**——`ContextMenuService::open_custom_popup`のみがpopup-scoped Environmentへ`PopupDismissAction`を設定でき、`EnvironmentScope`や`#[elwindui::theme]`経由でフレームワークの現在のdismissアクションを上書きすることはできない(`docs/specs/theme_environment_spec.md`§2参照)。同名のユーザー定義Key(`#[elwindui::environment_key(name = popup_dismiss, ..)]`)を同一crate内で宣言した場合は、その優先順位(ルール1)により通常のユーザーKeyとして書き込み可能になる——これは他の組み込みKey名のシャドーイングと同じ挙動であり、`popup_dismiss`という名前文字列自体を特別扱いして拒否するわけではない。

```rust
#[elwindui::component]
struct SettingsView {
    #[environment(locale_crate::locale)]
    locale: Locale,

    body: view! {
        TextBlock {
            text: format!("{}", locale.identifier())
        }
    }
}

#[elwindui::component]
impl SettingsView {}
```

両形式は排他的であり、bareで見つからない場合に完全修飾形式へフォールバックする、といった動作はしない。完全修飾形式で参照したKeyが宣言元crateに存在しない場合は、ElwindUI独自の診断ではなく`rustc`の「マクロが見つからない」エラーになる(13章ルール34参照)。`value`の型不一致はいずれの形式でも通常の`rustc`型エラーになる。内部方式は`docs/design/tools/environment_key_macro_design.md`を参照。

`#[environment]`フィールドは:

- 読み取り専用(`instance.field()`のgetterのみ。setter相当の操作は静的エラー)
- リアクティブ——参照元のEnvironment値が変化すると、依存する`view`の該当箇所だけが再同期される(§9「変更の伝搬」と同じ仕組み)
- 実体化時に固定される値ではなく親から継承される値であり、コンストラクタ引数にはならない
- public propertyではなく、component自身のstateでもなく、field自体はTwoWay Bindingのtargetにもならない

`#[param]`/`#[prop]`/`#[state]`/`#[bindable]`との併用は静的エラー(13章ルール33)。

**Observable値のEnvironment注入(Issue #138)**: Keyの`Value`を`viewmodel`/`store`の`Rc`にすると、Environment経由でObservableを注入できる。`view!`内で`field.property`(必要に応じてさらにネスト、§9)と書くと、その`#[environment]` fieldはObservable参照の取得元(owner)になる:

```rust
#[elwindui::environment_key(name = counter, value = std::rc::Rc<CounterViewModel>, default = CounterViewModel::new())]
pub struct CounterKey;

#[elwindui::component(inherits VerticalLayout)]
struct CounterView {
    #[environment(counter)]
    counter: Rc<CounterViewModel>,

    body: view! {
        TextBlock { text: format!("{}", counter.count) }
        Slider { value <=> counter.count }
    }
}
```

- 2種類の変化を区別して追跡する: (a)現在の参照先Observableのproperty変化(そのpropertyに依存する箇所だけを再同期)、(b)effective Environmentでそのkeyが指すインスタンス自体の変化(`EnvironmentScope`の上書き値の変化、`EnvironmentContext::set`、再mount時の再解決)。(b)では旧インスタンスの購読を解除し、新インスタンスを購読してから、そのownerに依存する箇所を現在値へ再同期する。同一`Rc`(ポインタ同一)の再設定では何もしない。
- 旧インスタンスのproperty変化はUIへ影響しない。`<=>`の書き戻しは書き込み時点のeffectiveな参照先に対して行う。
- 購読は参照先が`ObservableExt`を実装する場合にだけ張られる。`ObservableExt`を実装しないEnvironment値に対する`field.property`は、従来通りEnvironment値の変化時だけ再評価されるgetter呼び出しとなる。
- field自体は引き続き読み取り専用であり、`<=>`のtargetにできるのは参照先Observableの書込み可能property(`counter.count`)だけである。
- Keyの既定値はroot Environmentで初回解決時に一度だけ生成・共有されるため、上書きのない範囲では全componentが同一インスタンスを参照する(`docs/specs/theme_environment_spec.md`§2)。
- storeの共有インスタンス(`CounterStore::instance()`)をKeyの値として注入してもよい。Environmentの上書きはそのKeyから取得する参照だけを変え、store自体のsingleton identityは変えない。

`#[param]`初期化式中の`env::*`(§8「動的定数」)とは別の仕組みである。`env::*`は実体化時に一度だけ評価される静的な実行環境の値(`env::locale()`等)で、以後変化せず継承もされない。`#[environment(name)]`は親から継承され実行時に変化しうるリアクティブなUI context値であり、`EnvironmentScope`によってsubtreeごとに上書きできる(§5「`EnvironmentScope`」参照)。

### 添付プロパティ(`#[attached]`)

あるcomponentが宣言し、**任意の別要素が自分自身に設定できる**プロパティ(例:`Grid`が宣言する`row`/`column`)。
宣言したcomponent自身のインスタンスデータにはならない——スキーマ宣言のみで、宣言したcomponent自身の
コンストラクタ/生成structには一切現れない。

```rust
#[elwindui::component]
struct Grid {
    #[param]
    rows: Vec<GridLength>,
    #[param]
    columns: Vec<GridLength>,
    #[param]
    children: Vec<AnyView>,

    #[attached(default = 0)]
    row: i32,
    #[attached(default = 0)]
    column: i32,
}

#[elwindui::component]
impl Grid {}
```

```rust
#[elwindui::component(inherits ContentControl)]
struct FormPanel {
    body: view! {
        Grid {
            rows: [GridLength::Auto, GridLength::Star(1.0)]
            columns: [GridLength::Fixed(120.0), GridLength::Star(1.0)]
            row_spacing: 8.0
            column_spacing: 12.0
            TextBlock { text: "Header", Grid::row: 0, Grid::column: 0 }
            Button { text: "Click", Grid::row: 1, Grid::column: 1 }
        }
    }
}

#[elwindui::component]
impl FormPanel {}
```

- `#[attached]`フィールドは初期値(デフォルト)必須——設定しなかった要素に適用される既定値を表す
- 設定側の構文は`Owner::field: value`(Rustのパス区切り`::`)——`{}`内で通常の属性と自由に混在できる
- 値には、通常の属性と同じ式を書ける(§5)。読む値が変わると、更新される(`for`の項目、`if let`/`match`の束縛、`template_view!`の親のフィールドも同じ。Issue #468)
- `Owner`は静的には「`field`という名前の`#[attached]`フィールドを持つ既知のcomponentか」だけを検証する。
  設定先の要素が実際に`Owner`(例:`Grid`)の子孫であるかどうかは**検証しない**——対応する
  コンテナの外で設定しても静的エラーにはならず、単に無視される
- どのcomponentも`#[attached]`フィールドを宣言するだけで独自の添付プロパティを持てる。`UIElement`や
  フレームワーク側の変更は要らない。格納と読み出しの方式は[`codegen_design.md`](../design/tools/codegen_design.md) §3.5を参照
- 添付プロパティが実際にレイアウトへ反映されるのは、設定先の要素が仮想ビルトイン(`TextBlock`/`Rectangle`/
  `Ellipse`/`VerticalLayout`/`HorizontalLayout`/`Control`/入れ子の`Grid`)の場合、ネイティブリーフ
  (`Button`/`TextArea`/`TabView`)の場合、および`view`のrootがネイティブでないユーザー定義componentの場合である。
  `inherits NativeControl`を宣言せずに`view`のrootがネイティブ要素になるユーザー定義component(`Button`等を
  ラップするようなケース)への設定は未対応である

### コールバック型フィールド: `fn(...)` 糖衣構文

フィールドがコールバック(関数)型を持つ場合、`Rc<dyn Fn(...)>` や `Box<dyn Fn(...)>` のような
型消去表現をDSLソース上に直接書くことは禁止される(13章ルール25)。かわりに以下の糖衣構文を使う:

```
fn(引数型, ...)                // 戻り値なし、必須
fn(引数型, ...) -> 戻り値型      // 戻り値あり、必須
fn(引数型, ...)?                 // 省略可能。既定値は `= None` で明示する
```

`fn(...)`型のフィールドの意味は`#[param]`の有無でそのまま決まり、コールバック専用の追加
アトリビュートは存在しない:

- **`#[param]`付き** = 実体化時に固定される値計算コールバック。静的評価式(その場で束縛された
  クロージャ)のみ許可される。例: `item_id: fn(&Item) -> usize`, `render_item: fn(&Item) -> View`。
- **`#[param]`無し(既定の`prop`)** = 実行時に差し替え可能な通知コールバック、いわゆる
  イベントハンドラ。例: `on_select: fn(usize)`, `on_close: fn(usize)`。

```rust
#[elwindui::component]
struct ItemPicker {
    #[param]
    item_id: fn(&Item) -> usize,  // 値計算コールバック(paramなので実体化時固定)

    on_select: fn(usize),         // 通知コールバック(propなので実行時に発火・差し替え可)
}

#[elwindui::component]
impl ItemPicker {}
```

`on_*`の通知コールバックフィールドは、そのcomponentの公開形状(別クレートの`view!`から見える
プロパティ)に宣言として含まれる。フィールドの保存先は生成されず、component自身が
`set_<名前>(Box<dyn Fn(..)>)`を実装して保持・発火する(builtinの`TabView::set_on_select`と同じ形)。
呼び出し側の`on_x: |..| ..`はそのsetterへ配線される(Issue #334)。

### コールバック型フィールドへのクロージャ値構文

`fn(...)`型のフィールドに実際の値を渡す際の構文。パラメータは型注釈なしの識別子のみ(分解パターン不可)— 実際の型は宣言側の`fn(T0, T1, ...)`から**位置対応**で決まる。パラメータを取らない場合(`fn()`)は、クロージャを書かずベアパスの糖衣構文でも書ける:

```
||  式                       // パラメータ0個、式1つ
|param|  式                  // パラメータ1個、式1つ
|param, param2|  式          // パラメータ2個以上も可
|param, ...|  { 文; ... }    // 複数文のRustブロック本体
|param|  Type { .. }         // ネストした要素構築(値計算コールバック専用、後述)
<パス>                        // パラメータ0個の糖衣構文(`|| <パス>`と同義)
```

```rust
#[elwindui::component(inherits VerticalLayout)]
struct DocumentTabs {
    #[bindable]
    vm: std::rc::Rc<DocumentViewModel>,

    body: view! {
        TabView {
            on_select: |index| vm.select_tab(index)     // 1引数、式1つ
        }
        elwindui_custom_controls::CustomTabView {
            on_close_request: |index| {                  // 1引数、複数文ブロック
                vm.log_close(index);
                vm.close_tab(index);
            }
            on_add_request: vm.new_tab                    // 0引数、ベアパスの糖衣
        }
    }
}

#[elwindui::component]
impl DocumentTabs {}
```

- `render_content: |item| DocumentView { doc: item }`のような「ネストした要素を返す」形は`#[param]`側の値計算コールバック専有の形で、`on_*`のような通知コールバック(イベントハンドラ)には使えない(要素を返しても配線先がない)
- ブロック本体`{ 文; ... }`は式1つの本体と違い、他のDSL式のような「`vm.field`は自動的にゲッター/アクション呼び出しになる」糖衣を持たない**素のRust**として解釈される — アクションを呼ぶ場合は`vm.close_tab(index)`のように明示的に`()`を書く(`vm.close_tab`だけだと、存在しないフィールドへのアクセスとして扱われコンパイルエラーになる)。`vm`のような参照先の解決(`self.vm`相当への書き換え)自体は式本体と同様に行われる
- クロージャ本体内の`vm.field`/`vm.action(args)`のような参照は、他のDSL式と同じ規則で解決される(コード生成側の詳細は`docs/design/runtime/state_management_design.md`参照)

### `template_view!`: 型付きControlTemplateの値

normative contractは[`control_template_spec.md`](control_template_spec.md)に分離する。
`template_view!(|alias: Target| { ... })`は単独のRust式として`ControlTemplate<Target>`を生成する。
headerの`alias`がtemplate parentの名前、`Target`がexact target typeであり、期待される型からtargetを
推論しない。componentのdefaultだけは`Target`に`Self`を指定でき、standalone/reusable function form
ではconcrete targetを指定する。

単独の`template_view!`は、外側のRustの変数を裸の名前で参照できる(例: `Listing { items: items }`)。templateは何度でも
構築されるので、構築のたびに変数の値を複製する(Issue #464)。`Clone`でない値はコンパイルエラーになる。
変数が参照なら、複製するのは参照であり、参照先の値ではない。
変数のフィールドも`if th.on`、`for line in th.lines`、`text: th.name`のように読め、構築のたびにフィールドの値を複製する(Issue #466)。このときも、変数自身とフィールドの両方が`Clone`でなければならない。
普通のRustのフィールドの読み取りなので、変更には追従しない。捕捉したviewmodelのプロパティは`vm.name()`のようにgetterで読む。`for`のitemやclosureの引数が変数と同じ名前でも、その
有効範囲の外では変数を指す。
イベント処理と`on_mount`などのhookは、それぞれ変数の複製を持つので、同じ変数を要素の値や別のイベント処理でも読める。
イベント処理は何度でも呼ばれるので、通常のRustの`Fn`のclosureと同じく、`Copy`でない変数を読めるが、所有権は移せない
(`label.clone()`と書く)。複製するのは、式と`format!`・`vec!`の引数が読む変数と、`matches!(name, ..)`の`name`である。`Clone`でない
値は、`template_view!`の外で調べた結果を変数に入れるか、`Rc`に入れる。`println!`など他のマクロの中だけで読む変数は複製しないので、`Copy`でなければ`let label = label.clone();`のように式で先に読む。変数に入れたclosureをイベント処理から呼ぶことはできない。

イベント処理とhookでは、headerの`alias`を、`println!("{}", alias.title())`のようなマクロの引数の中でも読める。

```rust
#[elwindui::component(inherits ContentControl)]
struct RoundedPanel {
    #[prop(default = String::new())]
    label: String,

    template: template_view!(|panel: Self| {
        VerticalLayout {
            TextBlock { text: panel.label }
            ContentPresenter {}
        }
    }),
}

let environment = application_environment();
environment.set_control_template::<RoundedPanel>(Some(template_view!(|panel: RoundedPanel| {
    Border { TextBlock { text: panel.label } }
})));
```

`template:`はcomponentの型レベルdefault factoryであり、`#[prop]`やinstance propertyではない。
`EnvironmentContext::set_control_template::<C>(Some/None)`は最初のtemplate適用時に参照されるexact-type overrideである。
`None`はそのcontextでdefaultを選ぶ明示的なshadow entryであり、ancestor entryを削除する操作ではない。
`ControlTemplate<Base>`は`ControlTemplate<Derived>`へ自動変換されない。旧
`#[component(template = key)]`はmigration diagnosticでrejectする。

named reusable templateは通常のRust functionとして定義する。そのbodyは同じ
`template_view!(|alias: ConcreteTarget| { ... })` compiler、validator、factory、parent-alias semanticsを
共有する。専用の`#[control_template]` marker APIやnamed marker struct APIはない。
`ContentPresenter`は静的に0個または1個だけ許可し、dynamic region内や複数配置はrejectする。
`NativeControl`、非`Control` target、instance-level template、runtime re-template、TemplatePart、
VisualStateManagerは対象外である。

### `view! { .. }`を属性値とする糖衣構文(deferred view、Issue #162)

`ViewFactory`または`Option<ViewFactory>`型のフィールド(`UIElement.context_popup`や`TrayIcon.popup`等、`docs/specs/ui_spec.md`参照——どちらの型で受けるかは宣言側が決め、代入側の書き方は同じである)には、通常の式の代わりに裸の`view! { .. }`ブロックを直接書ける。これは新しい構築時ではなく**評価が遅延される**View — 実際に構築されるのは、そのフィールドの用途が定める「開かれた」時点(`context_popup`や`TrayIcon.popup`ならpopupが開かれた瞬間)である。

```rust
#[elwindui::component]
struct DocumentTabs {
    #[bindable]
    vm: std::rc::Rc<DocumentTabsViewModel>,

    body: view! {
        TabView {
            context_popup: view! {
                VerticalLayout {
                    TextBlock { text: vm.selected_label }
                    Button {
                        text: "Close"
                        on_click: vm.close_tab
                    }
                }
            }
        }
    }
}
```

- ブロック内は通常の`view!`本体と全く同じ文法(`on_mount`/`lets`/`if`/`match`/`for`を含む)であり、専用の制限は無い。
- ブロック内の裸の識別子は、そのブロックを**字句的に囲むComponent自身**の以下の範囲に対して、通常の`view!`本体と同じ名前解決規則で解決される。これはControlTemplateの宣言済みparent aliasによる明示的修飾とは別の規則である:
  - enclosing Component自身の`field`/`state`/`param`/`computed`/`environment`値(裸の一段名、例: `selected_label`)。
  - enclosing Component自身の`#[bindable]`ownerを経由した二段パス(例: `vm.selected_label`、`vm.close_tab`)。
  - enclosing Component自身の書込み可能な(`prop`/`state`の)field/state値への代入。
  - 上記のいずれにも該当しない裸の名前(モジュール定数、`None`、通常の自由関数呼び出しなど)は、通常のRustの名前としてそのまま残る。
  - ブロックを囲む`for`のitemと、`if let`/`match`の束縛は読めない(コンパイルエラー)。ブロックは後で、enclosing Componentの値だけから構築されるためである。
  - enclosing Component自身の**任意のメソッド**が暗黙に`self`扱いされるわけではない——ブロック内で明示的な`self`を書いた場合、それはenclosing Componentを指さない。
- 評価(構築)は宣言時点ではなく、そのフィールドの用途が定める時点で行われ、その時点でのenclosing Componentの現在値を読む。enclosing Componentが既に解放されている場合は何も構築されず、popupは表示されない。
- **ライブ更新**: ブロックが実際に開かれて(popupなら表示されて)いる間、上記のenclosing Component自身のfield/state/computed/environment値、および`#[bindable]` ownerを経由した値は、通常のComponent自身の`view!`本体が持つのと同じ購読・resync規則(`PropertyChanged`)に従ってライブ更新される——ブロックが閉じられれば、対応する購読も解放される。
- 内部方式は`docs/design/tools/codegen_design.md`§3.35、`docs/design/runtime/popup_context_menu_design.md`を参照。

---

## 5. 制御構文

Rust標準の制御構文(`for`/`if`/`match`)をそのまま採用し、専用のテンプレートディレクティブは設けない。`view!`の中でこれらを書いた位置は「動的領域」として扱われ、参照しているプロパティの値に応じて実際に生成されるUI要素が変わる——値が変化するたびに、その領域だけが差し替えられ、componentの`view`全体が再構築されることはない(§9「変更の伝搬」参照)。

| 構文 | 用途 | 条件/対象の書き方 | 生成されるUI要素 |
|---|---|---|---|
| `for item in collection` | コレクションの要素ごとに繰り返す | `collection`はプロパティ参照、owner path、または列挙型の`型パス::values()`(§7) | 各itemごとに1組ずつ |
| `if cond { .. } else { .. }` | 真偽値による条件分岐 | `cond`は真偽値のプロパティ参照、owner path、またはそれらを読む比較式・論理式 | 選択された1分岐のみ |
| `if let Some(name) = path { .. } else { .. }` | `Option<Rc<T>>`の有無による分岐と束縛 | `path`はowner path(§9) | 選択された1分岐のみ |
| `match value { .. }` | enumによる分岐(網羅性検査つき、単一フィールドvariantの束縛可) | `value`はenumのプロパティ参照またはowner path | 選択された1分岐のみ |

```rust
#[elwindui::dsl_struct]
#[derive(Clone)]
struct Item {
    name: String,
    value: i32,
}

#[elwindui::component(inherits VerticalLayout)]
struct ItemList {
    #[prop]
    items: Vec<Item>,
    #[prop]
    is_admin: bool,
    #[prop]
    status: Status,

    body: view! {
        // 繰り返し
        for item in items {
            Card { title: item.name, value: item.value }
        }

        // 条件分岐(真偽値の裸のプロパティ参照)
        if is_admin {
            Button { text: "管理画面" }
        } else {
            TextBlock { text: "権限がありません" }
        }

        // 分岐(網羅性検査つき)
        match status {
            Status::Loading => TextBlock { text: "読み込み中…" },
            Status::Error   => TextBlock { text: "エラー", foreground: "#c0392b" },
            Status::Ok      => TextBlock { text: "OK" },
        }
    }
}

#[elwindui::component]
impl ItemList {}
```

### `for`:繰り返し

`collection`の各要素ごとに、繰り返されるテンプレート(bodyの子要素)からUI要素が1組ずつ生成される。bodyには、リテラル要素、`EnvironmentScope`、`if`/`match`/`if let`、別の`for`を書ける(Issue #468)。`let`で宣言した要素は1つしか存在しないので、行とその中の分岐には書けない(コンパイルエラー)。

`collection`が変わった際にどの要素を作り直し、どの要素を使い回すかは、対象コレクションの型によって決まる:

- **`collection`が`Vec<Rc<T>>`型の場合**(またはbodyがitemを子componentの`#[bindable]`へ束縛している場合)、`Rc` identityをitem identityとして使う。同じ`Rc`実体は対応するUI要素・購読を再利用し、削除されたitemの要素は破棄する
- **それ以外の(`Rc`でラップされていない)コレクションの場合**、識別可能な安定したidが無いため、`collection`が変わるたびにその範囲のUI要素を丸ごと作り直す(既存の要素は再利用されない)。`collection`以外の値の変更では作り直さない

#### 行から読める値

bodyの属性値は、itemのほかに次の値を読める。`format!`等の引数と`{name}`形式の埋め込みも同じである(§9「式の走査とマクロ」)。

- componentのフィールド(`#[param]`/`#[prop]`/`#[state]`/`#[computed]`/`#[environment]`、および祖先が宣言したもの)を裸の名前で
- 行の外を起点とするowner path(`vm.title`、`vm.document.title`)
- 入れ子の`for`では、外側の`for`のitemも

itemの名前はcomponentのフィールドより優先される。外側と内側のitemが同名なら内側が優先される。

条件と属性の式では、itemはその値として比べられる(`if item == selected`、`if flag`)。itemに続くメソッド呼び出し(`item.label()`)も書ける。

`item.name`はitemの`name()`を呼ぶ。viewmodelとcomponentはこの関数を持つ。普通の構造体には`#[elwindui::dsl_struct]`を付けると、各フィールドの値を複製して返す`name()`が、フィールドと同じ公開範囲で生成される(Issue #468)。付けられるのは名前付きフィールドの構造体だけで、フィールドの型は`Clone`でなければならない。

これらの値が変わると、表示中の行のうち、その値を読む属性だけが更新され、行は作り直されない。これはitemの`Rc` identityの有無によらない。itemのpropertyが変わったときも、そのpropertyを読む属性だけが更新される(itemそのものを使う式やitemのメソッドを呼ぶ式は、itemのどのpropertyの変更でも更新される)。行が破棄されると、行の外の値に対する購読も破棄される。`<=>`の書き込み先にできるのは、その行のitemのpropertyだけである(§9)。

#### 行の中の`if`/`match`/`if let`(Issue #468)

書き方は`for`の外と同じで、bodyの直下にも、itemの要素の中にも書ける。条件と対象は上の「行から読める値」を読め、それが変わると評価し直される。選ばれる分岐が変わったときだけ、その行のその分岐の要素が破棄・構築される。同じ行のほかの要素と、ほかの行は作り直されない。行の中の`for`も、行の要素を保ったまま自分の範囲だけを更新する。1つの要素だけを持つcontent(`ContentControl`など)の直下に書くときは、`for`の外と同じく、どの分岐も要素をちょうど1つ持つ。

`if let`/`match`で取り出した値は、分岐の中の属性・条件・イベント処理で読める。`Rc<T>`の値は、同じ実体を指す間は分岐を保ち、別の実体に変わると分岐を作り直す。それ以外の値は、対象が変わるたびに分岐を作り直す。

#### 行のイベントハンドラ

行の要素の`on_*`ハンドラの本体では、その行のitemと、外側の`for`のitemを使える。書き方は§4「コールバック型フィールドへのクロージャ値構文」と同じ素のRustで、propertyは`it.name()`、`it.set_name(..)`のように読み書きする。

```rust
for it in items {
    TextBlock { text: it.name on_tapped: |_e| { selected = it.name(); } }
}
```

`Rc<T>`のitemは同じ実体を指す。それ以外のitemは、行を作った時点の値である。名前が重なったときは、ハンドラの引数、内側のitem、外側のitem、componentのフィールドの順に優先される。ハンドラが保持するitemは、行が破棄されると解放される。

#### 遅延`for`

子要素の格納先が`#[content(field, lazy)]`(付録A)を宣言した要素(現在は`CustomListView`)の直下に置いた`for`は、itemのUI要素をまとめて生成しない。要素の側が、必要になったitemだけを生成し、不要になったら破棄する。書き方と、固定要素・`if`/`match`の分岐との混在、子の並び順は通常の`for`と同じである。違いは次のとおり:

- itemの要素は、表示のために必要になったときに生成・mountされ、範囲から外れるとunmountされて購読ごと破棄される。要素の中だけにある状態は残らない。
- 生成のたびに、その時点のitemとcomponentの値を読む。生成済みの要素は、通常の`for`と同じくitemとcomponentの変更に追従する。
- ownerのcomponentが破棄された後は、componentを参照するitemは生成されない。
- itemのテンプレートに付けた`transition`は効かない。
- bodyの直下に書いた`if`/`match`/`if let`/`for`は、中身の数によらず、リストの1行になる(中身を縦に並べる)。何も表示しない分岐も1行として残るので、行そのものを減らすには`collection`を絞る。

### `if`/`match`:条件分岐

`match` は列挙体の全メンバーを網羅していれば `_ =>` を省略できる。網羅されていない場合はコンパイルエラーとなる(Rustの`match`と同じ挙動)。

`match`の腕は`パターン => { 子要素… }`のブロック形のほか、子が1つなら`パターン => 要素 { … },`・`パターン => let要素の名前,`のブロックなし形でも書ける(rustfmtはマクロ本体の`{ X {} }`/`{ pinned }`の腕をこの形に書き換えるため、どちらも同じ意味として受け付ける)。

`if`の条件には、属性の値と同じく、読む値を静的に特定できる式を書ける(Issue #466)。プロパティ参照とowner path(§9)のほか、比較(`==`/`!=`/`<`/`<=`/`>`/`>=`)、`!`/`&&`/`||`、四則演算、かっこを使える。owner pathの値にはメソッドも呼べる。条件は、読んでいるどの値が変わっても評価し直され、結果が変わったときだけ分岐が差し替わる。

```rust
if vm.count > 0 && !busy { TextBlock { text: "ready" } }
if mode == Mode::Edit { Editor {} } else { Viewer {} }
if !vm.name.is_empty() { TextBlock { text: vm.name } }
```

`cfg!(..)`は値の変わらない条件として書ける。自分のfieldに対するメソッド呼び出し(`name.len() > 0`)や関数呼び出しのように、読む値を静的に特定できない条件はコンパイルエラーになる。`#[computed]`に分解する。単独の`template_view!`は任意のRust式を受け付けるので、このエラーにはならない。Rustの`if`と同じく、条件の中に構造体リテラルを書くにはかっこで囲む。

`match`の対象はプロパティ参照またはowner path(§9)のみを受け付ける。enumの値ごとの分岐には、網羅性が検査される`match`を使う。

`if`/`match`の各分岐(`else if`チェーンを含む)には、さらに`if`/`match`/`for`を入れ子で書ける——`else if`は`else`ブロックの中にネストした`if`が1つある形として扱われる。

実際にUI要素として構築されるのは、選択された1つの分岐だけである——選択されなかった分岐は構築されない。条件/`match`対象の値が変わって選択される分岐が切り替わると、それまで構築されていた要素は破棄され、新しく選択された分岐が構築される(分岐間で要素が使い回されることはない)。

ただし、分岐の中に子要素として置いた`let`要素(§3。分岐の直下に裸の識別子で置いてもよい)は分岐ではなくviewが持つ要素なので、分岐が切り替わっても破棄されない。その分岐から外れるだけで(状態・購読はそのまま保たれる)、その分岐が再び選ばれると同じインスタンスが分岐内の元の位置に付き直す。`let`要素がunmountされるのは、それを持つcomponentがunmountされるときである(ControlTemplateの`let`要素は、テンプレートを適用したcontrolがunmountされるとき)。`let`要素以外の分岐の要素は、隣に`let`要素や入れ子の`if`/`match`/`for`があっても、分岐が選ばれるたびに新しく構築される。

### `if let` / `match`の束縛(Issue #138)

Rust標準の`if let Some(..) =`/`match`の構文で、Optionalやvariant payloadのObservableを分岐内で非Optionalのownerとして扱える:

```rust
body: view! {
    if let Some(doc) = vm.document {
        TextBox { text <=> doc.title }
        Button { text: "保存", on_click: || doc.save() }
    } else {
        TextBlock { text: "未選択" }
    }

    match vm.state {
        DocState::Loaded(doc) => TextBlock { text: doc.title },
        DocState::Empty => TextBlock { text: "空" },
    }
}
```

- `if let Some(name) = path`の`path`は§9のowner path(`#[prop]`/`#[state]`/`#[computed]`の裸参照、`#[bindable]`/`#[environment]`/store/束縛名を起点とするproperty path)で、値の型は`Option<Rc<T>>`でなければならない。`else`は省略できる。比較式・任意のRust式は書けない。
- `match`のarmには、`_`・unit variantに加えて、**フィールドが1つのtuple variantの束縛**(`Some(doc)`、`DocState::Loaded(doc)`)を書ける。複数フィールドのvariant、struct variant、ガード(`if`)、`|`パターン、ネストしたパターンは書けない。
- 束縛名は分岐内だけで有効なownerになる。payloadが`Rc<T>`なら、分岐内で`name.property`のOneWay・TwoWay・さらなるネスト・入れ子の`if`/`match`/`for`・子componentの`#[bindable]`への受け渡しに使える。payloadが`Rc`でない場合は値の読み取り(OneWay)だけに使え、`<=>`のtargetにはできない。束縛名は自componentのfield名・owner名・外側の束縛名・`for`の束縛名と衝突してはならない。
- **identityは構造位置で決まる**: 分岐(arm)が切り替わるのは`None`⇔`Some`の変化、またはvariantの変化のときだけである。同じ分岐のまま値だけが別の`Rc`(または別の値)に変わった場合は、分岐内の要素を維持したまま束縛だけを張り替え、束縛に依存する属性・動的領域だけを再同期する。同一`Rc`(ポインタ同一)での再通知では何もしない。
- 分岐内のclosure(`on_click`等)とTwoWayの書き戻しは、束縛を構築時の値で捕捉せず、**呼び出し時点の現在の束縛**に作用する。張り替え前の旧ownerのproperty変化はUIへ影響せず、旧ownerへ書き戻すこともない。
- 分岐の要素は、`on_mount`/`on_unmount`の中で、その分岐の対象の値を変えてよい。`for`の行の要素も、囲む分岐の対象の値、`for`が回すcollection、行の項目のプロパティなど、行が読む値を変えてよい。表示は最後の値に揃い、構築の途中で分岐が閉じた場合や行が不要になった場合、それまでに作った要素はunmountされる。
- 例外として、束縛そのもの、または束縛を通して読む値(`k.name`、`format!("{}", k.name)`)を子componentの`#[bindable]`/`#[param]`へ渡している子要素は、受け手が構築後に差し替えられない契約のため、束縛の`Rc` identityが変わったときにその子要素だけを作り直す(兄弟要素は維持される)。同じ`Rc`の`name`だけが変わったときは作り直さない。入れ子の分岐の束縛を複数読む場合は、どの束縛が変わっても作り直す。受け手は分岐内のどの深さ(レイアウトの内側など)にあってもよく、受け手だけが作り直され、囲むレイアウト・兄弟要素はそのまま維持される(作り直される旧い受け手はunmountされる)。組み込みの要素など、型の宣言をこの`view!`から参照できない要素では、`format!("{name}")`のように束縛そのものを読む式を渡した場合も同じ扱いになる。作り直された受け手自身が親の子要素として置かれる(包む要素は挟まらず、`Grid::row`等の付属プロパティ・modifierは受け手自身に付く)。受け手自身が子要素を持つ場合はその子要素ごと作り直され、子要素内の`if`/`match`/`for`は作り直した受け手の中で改めて構築される。子要素として置いた`let`要素は作り直されず、同じインスタンスが新しい受け手へ移る。`EnvironmentScope`の内側にある場合は作り直した受け手もscopeのEnvironmentでmountされ、単一の子要素しか持てない親(`ContentControl`の`content`等)の唯一の子である場合もその位置で置き換えられる。ControlTemplate内でも同じである。
- 束縛名は同一`view!`内で一意でなければならない(`if let`/`match`ごとに別の名前を付ける)。
- 同じ`view!`(または`template_view!`)が分岐の外で読む名前は、束縛名にできない(Issue #464)。自分のsubjectも分岐の外なので、`if let Some(vm) = vm.selected`はコンパイルエラーになる。祖先が宣言した`#[bindable]`や`#[prop]`、`template_view!`の外側の変数の名前にも当てはまる。分岐の中に置く`let`の要素は、その分岐の束縛を読める。

### 子要素の格納先フィールドによる制約

子要素の格納先フィールド(付録A `#[content(field_name)]`参照)がリスト型(`Vec<..>`/`ListExt<..>`)の場合、`if`/`match`/`for`のいずれも使える(前節の入れ子ルールも同様)。フィールドが単一値型(例:`ContentControl`/`Window`の`content: Rc<dyn UIElementExt>`)の場合は`if`/`match`のみ使え、`for`は使えない(可変長のリストは単一の格納先に収まらないため)。単一値のフィールドで`if`/`match`を使えるのは、型が`UIElement`を受け取る場合だけで、`MenuBarItem`の`submenu`と`ApplicationMenu`の`menu_bar`では使えない。単一値フィールド配下の`if`/`match`は、入れ子も含めたあらゆる分岐が最終的にちょうど1個の要素に還元できなければならない(1分岐に複数の裸の子要素を書くこともできない)。単一値または`Vec<..>`のフィールドを`content: Rectangle {}`のように名前で書き、同じ要素に裸の子要素も書くと、コンパイルエラーになる。

### `EnvironmentScope`:subtreeへのEnvironment override

`view!`内で`EnvironmentScope { key: value ... }`と書くと、その内側のchildrenに限り指定したEnvironment Key(`docs/specs/theme_environment_spec.md`参照)の値を上書きできる。`key`は`#[elwindui::environment_key]`で定義されたKeyの名前、`value`はそのKeyの`Value`型に一致する式。

```rust
body: view! {
    EnvironmentScope {
        locale: Locale::new("en-US")

        SettingsView {}
    }
}
```

`#[environment(name)]`と同様、`key`は同一crate内のbare識別子(`locale`)に加えて、クレート境界を越えた完全修飾形式(Issue #129)も取れる:

```rust
body: view! {
    EnvironmentScope {
        locale_crate::locale: Locale::new("en-US")

        SettingsView {}
    }
}
```

ただしこちらは、任意の深さのパスを書ける`#[environment(name)]`の完全修飾形式と異なり、**必ずちょうど1個の`::`**(クレート名/エイリアス + キー名)でなければならない——多段モジュールパスは書けない(`docs/design/tools/environment_key_macro_design.md`参照)。

- `key?: value`(Issue #138)と書くと、`value`は`Option<K::Value>`になり、`Some(v)`の間だけ`v`で上書きし、`None`の間は上書きせず親の値を継承する。値が`Some`から`None`に変わるとoverrideがclearされ、scope内で既に購読しているcomponentも親の値へ戻って再同期される(逆に`None`から`Some`に変わった場合も、既存の購読者は新しいoverrideへ移る)。完全修飾形式でも`crate_name::key?: value`と書ける
- `EnvironmentScope`自身はUI要素・Render nodeを生成しない——親のEnvironmentをderiveし、指定したKeyだけを上書きした派生Environmentをchildrenに渡すだけである
- 上書きされなかったKeyは親のEnvironment値をそのまま参照する(`docs/specs/theme_environment_spec.md`の継承規則を参照)
- `EnvironmentScope`は入れ子にできる——内側の`EnvironmentScope`は自身を囲む(外側の)`EnvironmentScope`の派生Environmentからさらにderiveする
- `EnvironmentScope`の直下、または`EnvironmentScope`直下の`if`/`match`分岐内に書かれた裸の要素は、いずれもscopeのEnvironmentを受け取る。`EnvironmentScope`の内側の`if`/`match`分岐も、ほかの分岐と同じく選ばれたときに構築され(§5「`if`/`match`:条件分岐」)、scopeのEnvironmentでmountされる。
- 逆に`if`/`match`分岐の中(分岐の直下、または分岐内の要素の子)に書いた`EnvironmentScope`は分岐のものであり、分岐が選ばれるたびにその時点の上書き値で改めてderiveされ、分岐が選ばれている間は上書き値の変化がその場で反映される(内側の要素は作り直されない)。分岐の直下に書いた場合も`EnvironmentScope`自身は要素を生成せず、その子要素が分岐の要素として親に置かれる。
- `EnvironmentScope`の直下に`for`を直接書いた場合も同じである。初回構築時の各itemと、collectionの後続refreshで追加される各itemは、scopeの同じEnvironmentでmountされる。scope overrideの値が変化した後に追加されたitemも現在の値を観測する

---

## 6. 値制約(アトリビュートによる数式的表現)

制約はRustのアトリビュート構文(`#[derive(...)]` と同じ見た目)で表現し、数式的な区間・パターンで記述する。

| 記法 | 意味 |
|---|---|
| `#[range(0..=1)]` | 閉区間 |
| `#[range(0..100)]` | 半開区間 |
| `#[range(0..=100)] #[step(5)]` | 区間+刻み幅(multipleOf相当) |
| `#[length(3..=16)]` | 文字列長の範囲 |
| `#[pattern(r"^[a-z]+$")]` | 正規表現 |
| `#[format(email)]` | 組込み検証型(email, url, color_hex 等) |
| `#[check(expr, message = "...")]` | 相関検証(数式化できない場合) |

```rust
#[elwindui::component]
struct LoginForm {
    #[prop(default = "guest")]
    #[length(3..=16)]
    #[pattern(r"^[a-zA-Z0-9_]+$")]
    username: String,

    #[format(email)]
    email: String,

    password: String,

    #[check(password == confirm_password, message = "パスワードが一致しません")]
    confirm_password: String,
}

#[elwindui::component]
impl LoginForm {}
```

`#[range]`・`#[step]`・`#[length]`は、componentの`#[param]`/`#[prop]`と、`viewmodel`/`store`の`#[observable]`に付けられる。

- `#[range]`と`#[step]`は数値型に付ける。`#[step]`は`#[range]`と組で使い、値が区間の始まりから刻み幅の倍数だけ離れていることを求める。小数は丸めの誤差を許す。
- `#[length]`は`String`に付け、文字数(`chars().count()`)で数える。
- `Option<T>`では、`None`は違反にならない。
- 区間は両端を、刻み幅とともに数値リテラルで書く。整数型と`#[length]`では整数で書く。満たせる値がない区間、`#[range]`のない`#[step]`、型に合わない制約は、コンパイルエラーになる。

**検証タイミング:**

- リテラル値による制約違反 → ビルド時静的エラー。既定値、同じcrateのcomponentへの属性値、`new!`の値が対象である。`if`/`match`の枝、`once!(..)`、`Some(..)`の中のリテラルも調べる。既定値を書かない`#[prop]`は型の既定値(`0`、`""`、`None`)から始まるので、それが違反になる型では、満たす既定値を書くか`#[param]`にする
- 構築時の最初の値が違反している場合 → panic。保つべき元の値がないため。既定値は、使用箇所が別の値を与えても検査する
- 実行中の代入(setter、属性の再評価、`<=>`の書き戻し)が違反している場合 → 代入を無視して元の値を保ち、型名・フィールド名・値(長い文字列は省略する)・制約を標準エラー出力へ出す。そのフィールドの変更通知だけは送り、結び付いた表示は元の値へ戻る

---

## 7. 列挙体(enum)

値候補があるフィールドは共用体を書き捨てず、名前付き `enum` として定義する。Rustのenum構文をそのまま採用する。

```rust
#[elwindui::dsl_enum]
enum Orientation {
    Horizontal,
    Vertical,
}

#[elwindui::dsl_enum]
enum ThemeMode {
    #[label(t!("enum-theme-light"))]
    Light,
    #[label(t!("enum-theme-dark"))]
    Dark,
    Auto,
}

#[elwindui::dsl_enum]
enum LogLevel {
    Debug = 0,
    Info = 10,
    Warning = 20,
    Error = 30,
}
```

- 値の参照は `EnumName::Member` というパス形式で書く(裸の文字列リテラルの直書きは型不一致として静的エラー)。**パスの綴り方は通常のRustの`use`と同じ**——`use`で導入した短い名前をそのまま`Member`側に使ってよく、クレートを跨いだフルパスを書く必要はない。`#[elwindui::dsl_enum]`が付くのは通常のRust `enum`であり(下の2つの関数を加え、`#[label(..)]`を取り除くだけである)、名前解決は通常のRustコンパイラ規則に従う(§11参照)
- `EnumName::values()` は全メンバーを宣言順に並べた配列を返す(`for`との組み合わせで選択UIを自動生成できる)。`for`の対象に書ける呼び出しは、この`型パス::values()`だけである
- `#[label(...)]` アトリビュートで表示名(文字列か`t!(..)`)を付与でき、`member.label()` で文字列を取得する。付けなければメンバー名を返す
- `match` と組み合わせることで、全メンバーを処理しているかどうかの網羅性検査が働く。**別クレートから`use`したenumも含め、非網羅的な`match`は必ずコンパイルエラーになる**(検査の方式は`docs/design/tools/codegen_design.md`§3.3参照)

```rust
#[elwindui::component(inherits VerticalLayout)]
struct ThemeModeList {
    body: view! {
        for m in ThemeMode::values() {
            TextBlock { text: m.label() }
        }
    }
}

#[elwindui::component]
impl ThemeModeList {}
```

匿名の共用体型(`"a" | "b"` のようなインライン列挙)は採用しない。Rustに無名enumがないことと整合させ、値集合を扱う手段は常に名前付き `enum` に一本化する。

---

## 8. 動的定数(env)

「実体化時に一度だけ確定し、以後は変化しない」値を扱うための仕組み。`#[param]` の静的評価式の例外として参照を許可する。

```rust
use elwindui::env;

#[elwindui::component]
struct DateLabel {
    #[param(default = env::locale())]
    locale: String,
}
```

- `env::locale()` — OSで利用者が最も優先する表示言語(`"ja-JP"`のようなBCP 47の形の`String`)。取得できなければ`"en-US"`
- `env::direction()` — その言語の文字の向き(`"ltr"`または`"rtl"`)。取得できなければ`"ltr"`

OSによる分岐には、Rustの`cfg!`を使う(Issue #468)。値が変わらないので、`#[param]`の既定値、`#[computed]`、`view!`の条件と属性のどこにでも書ける。

```rust
#[elwindui::component]
struct TitleBar {
    #[param(default = if cfg!(target_os = "macos") { "traffic-light".to_string() } else { "caption".to_string() })]
    style: String,
}
```

`env::*`は実体化時に一度だけ確定する静的な実行環境の値であり、親から継承されたり実行時に変化したりはしない。UI階層に沿って継承され、実行時に変化しリアクティブに再同期される値は`Environment`(4章「`#[environment(name)]`」、`docs/specs/theme_environment_spec.md`参照)を使う。

---

## 9. データバインディング

**データバインディング**とは、UI要素の属性値をcomponentの状態(フィールド)に結び付け、状態が変化したときにUIの表示を自動的に追従させる仕組みである。手続き的に「値が変わったら該当するUI要素を書き換える」というコードを書く必要はなく、`view!`の中で属性値をフィールド参照として書くだけでよい——状態が変化すると、それに依存する箇所だけが再同期される(§5の制御構文がどうUI要素を生成するか、後述の「変更の伝搬」も参照)。

バインディングには向きがあり、componentの属性値(`property: value`の`value`部分)の**書き方**によってどの向きになるかが決まる: UIへ一方向に反映するだけのもの(OneWay)、初期値を一度だけ渡すもの(Once)、UIでの入力をcomponentの状態へ書き戻すもの(TwoWay)の3種類がある:

| 書き方 | 更新タイミング |
|---|---|
| `property: expr` | 依存解析による自動分類(下記)——OneWay(依存先が変わるたびに再評価)またはOnce(初期化時に一度だけ) |
| `property: once!(expr)` | 常にOnce(初期化時に一度だけ評価。依存解析自体を行わない) |
| `property <=> target` | TwoWay(値の変更が双方向に伝わる。書き方は明示的) |

```rust
#[elwindui::component(inherits VerticalLayout)]
struct VolumeSlider {
    #[state(default = 50.0)]
    volume: f32,

    body: view! {
        Slider { value <=> volume }
        TextBlock { text: format!("{}%", volume) }
        TextBlock { text: once!(format!("initial: {}%", volume)) }
    }
}

#[elwindui::component]
impl VolumeSlider {}
```

上の例では、`Slider`の`value`はTwoWay(`volume`の変化がスライダーの表示位置に伝わり、スライダー操作も`volume`に書き戻る)、1つ目の`TextBlock`はOneWay(`volume`が変わるたびに再評価)、2つ目の`TextBlock`はOnce(構築時の`volume`の値でメッセージを1回だけ組み立て、以後`volume`が変わっても更新されない)になる。

### `property: expr` の自動分類

依存解析によって、`expr`の中に**リアクティブな参照**が見つかるかどうかで自動的に分類する:

- **見つかれば OneWay**(依存先が変わるたびに再評価): 自componentの`#[prop]`/`#[state]`/`#[computed]`フィールドへの裸参照、または下記の**owner path**
- **見つからなければ Once**(初期化時に一度だけ評価): リテラル・`#[param]`フィールドの参照のみで構成される式

### Observable参照: owner path

`view!`内でObservable(`viewmodel`/`store`等の`ObservableExt`実装型)のpropertyを参照する形を**owner path**と呼ぶ。owner pathは「取得元(root)」と「property path」から成る:

| 取得元(root) | 書き方の例 | 参照先の同一性 |
|---|---|---|
| `#[bindable]` field(継承したものを含む) | `vm.count` | 構築時に固定 |
| store singleton | `CounterStore::instance().count`(§3) | プロセス全体で固定 |
| `#[environment]` field | `counter.count`(§4) | effective Environmentの変化で交換されうる |
| `if let`/`match`の束縛(§5) | `doc.title` | 束縛の張り替えで交換されうる |
| `for`のitem(§5) | `item.title` | itemごとに固定 |

- **ネスト**: property pathは任意段数書ける(`vm.document.title`、`CounterStore::instance().selection.item.name`)。中間のpropertyは`Rc<U>`(Observableな`U`)を返さなければならない。中間propertyの値が別の`Rc`に変わると、それより下流の購読を旧インスタンスから解除して新インスタンスへ張り直し、依存する箇所を現在値へ再同期する。旧インスタンスのproperty変化はUIへ影響しない。
- **Optional chaining**: 中間propertyが`Option<Rc<U>>`の場合はRustの`?`で連鎖する(`vm.document?.title`)。`?`を含むowner pathの値は`Option<T>`になり、その外側に通常のRust式を続けてよい(`vm.document?.title.unwrap_or_default()`、`vm.document?.title.map(|t| t.len())`)。値が`None`の間はその先を購読せず、`Some`になった時点で購読する。`?`による書き換えはowner pathの範囲だけに適用され、それ以外の`?`(`Result`等)は通常のRust式のままである。
- 依存はowner pathごと・propertyごとに区別される。無関係なpropertyの変化では再評価しない。1つの式に複数のowner pathがあれば、そのすべてに依存する。
- **適用範囲**: owner pathと`if let`/`match`の束縛はcomponent自身の`view!`(`if`/`match`/`if let`/`for`を含む)、deferred view(`context_popup: view! { .. }`等。enclosing componentのfieldを起点とするowner pathはenclosing component経由で追従する)、置換可能なControlTemplate(`template_view!`。templated parentのproperty(`templated_parent.shell.document.title`、既定テンプレートでは裸の`shell.document.title`)を起点にできる)で使える。ControlTemplate内では、参照しているpropertyが変化したときにだけ、テンプレート本体の通常の再同期が行われる。templated parentのproperty自体が`Option<Rc<U>>`の場合も`?`で連鎖できる(`templated_parent.selected?.title`、既定テンプレートでは`selected?.title`)。
- 存在しないpropertyや型の不一致はコンパイルエラーになる(§13ルール12)。

### 式の走査とマクロ

属性の値には、読む値を静的に特定できるRustの式を書ける。`if`の条件(§5)と同じ演算のほか、`as`、`if`/`match`の式を使える(`spacing: gap * 2.0`、`text: if busy { "..." } else { "OK" }`、Issue #468)。添付プロパティと`EnvironmentScope`の値も同じである。属性の間の`,`は省けるが、次の行が`-`・`(`・`[`などで始まり式の続きとも読めるときは、続きとして読む。

依存解析は、式の中と、引数の構文が決まっている標準マクロの引数の中を対象にする。対象は`format!`・`format_args!`・`vec!`・`print!`・`println!`・`eprint!`・`eprintln!`・`write!`・`writeln!`・`panic!`・`assert!`・`assert_eq!`・`assert_ne!`(`debug_`付きを含む)・`matches!`・`dbg!`である(Issue #468)。それ以外のマクロ呼び出し(不透明マクロ)では、引数の中に書かれたowner path(`vm.count`、`vm.document?.title`、`型パス::instance().field`)だけを依存として追跡し、マクロにはその現在値が渡る。末尾が呼び出し(`vm.save()`)の場合は、呼び出しの手前までがowner pathである。owner pathが1つも見つからない不透明マクロは、依存を静的に特定できない式としてビルド時エラーになる(`once!(..)`で囲むか`#[computed]`へ分解する)。依存を黙ってOnce扱いにすることはない。イベント処理やhookの中の不透明マクロも、文として書いたもの(`println!("{}", vm.name);`)を含めて、引数のowner pathを現在値として読む。引数の中で束縛した名前(`rows.iter().all(|vm| vm.ready)`の`vm`、`let`、`match`の分岐)は、その束縛の有効範囲でだけ束縛を指し、同じ呼び出しのほかの場所ではowner pathとして読む。独自の文法を持つマクロの引数は、前から順に、Rustとして読める部分をRustとして扱う。`=>`の前や、`if`の条件が付いた部分がpatternとして読めるとき(`vm => ..`、`Some(vm) => ..`)は、その名前を次の`,`か`;`まで束縛とみなす(小文字の関数の呼び出し`key(vm) => ..`は式である。`,`のない分岐の並びでは、次の分岐まで)。これ以外の形でマクロが名前を束縛するとき(`vm in rows => ..`、`vm := ..`など)は、束縛とわからない。ownerと違う名前を使う。ただし、文として書いたマクロの中の`型パス::instance().field`は、storeかどうかを区別できないので、書いたままのRustとして扱う(storeの値は`型パス::instance().field()`と書いて読む)。読み取りは式に置き換わるので、`vm.name`をtokenの並びとして受け取るマクロ(`$a:ident . $b:ident`)には、イベント処理でもhookでもowner pathを渡せない。ローカル関数の中では、式として書いた不透明マクロの引数のstoreのowner path(`型パス::instance().field`)だけを現在値として読む。`macro_rules!`の定義の中は書き換えない。§3の`#[computed(expr = ...)]`の依存検出にも同じ制約がある。`#[computed]`は、読んだowner pathの変化にも`view!`と同じように追従する。`vm.count()`のように引数のないgetterの呼び出しでownerを読む式は、依存を特定できないのでコンパイルエラーになる(`vm.count`と書く)。`vm.clone().count()`や`Rc::clone(&vm).count()`、`let`でownerに別名を付けること(`let other = &vm;`)も同じである。ownerを関数やclosureに渡した先で読む値と、コレクションの要素のgetterで読む値(`vm.items.iter().map(|item| item.count())`)は、依存として検出できず、その変化には追従しない(`vm.items`自体の変化には追従する)。フィールドは宣言の順番に関係なく読める。互いに読み合う`#[computed]`はコンパイルエラーになる。ただし、祖先の`#[computed]`と、それを`#[overrides]`した派生の式が互いに読み合う場合は、1つの型の宣言だけからはわからない。このような宣言は誤りであり、最初の値は定まらず、値が変わった時にpanicする。`view`もテンプレートも持たないcomponentの`#[computed]`は、ownerの変化を購読できないので、owner pathを読めない。解析の方式は[`observable_reference_design.md`](../design/tools/observable_reference_design.md)を参照。

### `once!(expr)`:明示的なOnce

`property: once!(expr)`は上記の自動分類を行わず、初期化時に一度だけ評価する。`expr`の中にリアクティブな参照があっても無視される——「初期表示時の値を固定表示したいが、式の中身自体はリアクティブなフィールドを使って書きたい」場合に使う。

### `property <=> target`:明示的なTwoWay

`<=>`の右辺(`target`)に書けるのは次のいずれかに限る:

- 同一componentの`#[prop]`/`#[state]`フィールド(`<=>`は`view`を持つcomponentの中でしか書けないため、§4のとおりこれらは常に書き込み可能)
- 末端が書込み可能なproperty(`#[observable]`または`#[prop]`)であるowner path(`vm.count`、`CounterStore::instance().count`、`counter.count`、`doc.title`、`vm.document.title`)。式は不可。`#[computed]`/`#[async_computed]`等の読み取り専用propertyは書けない。owner pathに`?`を含むものは書けない(`if let Some(doc) = ..`で外すか、子componentの`#[bindable]`へ渡してから書く)。書き戻しは書き込み時点のowner(張り替え後の現在の参照先)に対して行う
- 安定した`for` itemの`item.property`——ただしitemの列が明示的な`Vec<Rc<T>>`または`#[observable] Vec<T>`として生成されるviewmodel collectionである場合に限る(§5の`for`要素再利用の仕組みが安定したidを提供できることが前提)。この場合`property`は対象の`#[prop]`または`#[observable]`でなければならない。`for`が入れ子のときは、外側の`for`のitemも書ける。列には、fieldのほかに、外側の`for`のitemの列(`item.subs`)、`if let Some(c)`で取り出した値の列(`c.items`)、途中のownerの列(`vm.document.rows`)も使える。`Some`以外のpatternで取り出した値の列は使えない。`for`の中では、componentのフィールドと`vm.count`の形は書けない(コンパイルエラー)。storeと`vm.document.title`の形は書ける

`<=>`の widget→model 方向(ユーザー操作で値が変わったときの書き戻し)は、`target`のsetterを1回呼ぶのと同じであり、そのpropertyに依存する箇所だけが再同期される。

### 変更の伝搬

OneWayの再評価とTwoWayの model→widget 方向の反映は、**componentの`view`全体を再構築せず、変化したプロパティに依存する属性・動的領域だけを更新する**。参照先ごとの契約は次のとおり:

1. **同一component自身の`#[prop]`/`#[state]`/`#[computed]`フィールド**: 変更すると、依存する`view`の該当箇所と依存する`#[computed]`だけが更新され、そのcomponent専用の型付き通知(`{Component}Property`)が発火する。
2. **祖先componentが宣言したフィールド**(§3「祖先が宣言したフィールドへの派生`view`からのアクセス」): 格納先と通知は宣言した祖先にある。派生`view`では、変更されたプロパティに依存する箇所だけが更新され、無関係なプロパティの変更では何も再評価しない。生成componentの`ObservableExt::subscribe_property_changed`は、自分自身のプロパティに加えて祖先が宣言したプロパティの変更も名前で通知する。型付きの`subscribe_property_changed({Component}Property)`は自分自身のプロパティだけを通知する。
3. **`#[bindable]`で保持しているviewmodel**: `#[observable]`のsetterは代入後に型付き`PropertyChanged`を発火し、そのpropertyに依存する箇所だけが更新される。例えば`TextArea { text <=> doc.content }`の入力は、その`TextArea`と`doc.content`に依存する表示だけを更新し、親の`TabView`の`children`コレクションを再同期しない。
4. **store・`#[environment]`・束縛・ネストを起点とするowner path**: (3)と同じ通知で更新される。参照先が交換されうるowner(`#[environment]`、`if let`/`match`の束縛、ネストの中間property)では、旧参照先の購読を解除し、新しい参照先を購読してから、依存箇所を現在値へ再同期する。交換前の参照先からの通知が交換後のUIへ影響することはない。

購読は、それを使うcomponent・動的領域・`for`の行が破棄されると解除される。Observableがcomponentを、行がcomponentを延命することはない。`once!(expr)`は購読を作らない。

`for`の行が行の外の値を読む場合(§5「行から読める値」)も、その値を読む行の属性だけが更新される。`for`/`if`/`match`の構造変更(§5参照)は、親view全体ではなく対応する動的領域だけを差し替える。依存プロパティを静的に特定できない任意のRust式はビルド時エラーとなり(前述「式の走査とマクロ」)、必要な計算は`#[computed]`または解析可能なprop参照・owner pathへ分解する。

内部の通知経路と購読の所有は[`observable_reference_design.md`](../design/tools/observable_reference_design.md)と[`state_management_design.md`](../design/runtime/state_management_design.md)を参照。

---

## 10. 多言語対応(i18n)

翻訳文言は独自フォーマットを持たず、業界標準の **Fluent(.ftl)** をそのまま採用する。DSL側は `t!` マクロでFluentのメッセージIDを参照するだけで、複数形・性別分岐・日付/数値フォーマットはFluent自身の構文(`select`式、`NUMBER()`/`DATETIME()`関数)に委譲する。

```rust
#[elwindui::component(inherits VerticalLayout)]
struct OrderSummary {
    #[prop]
    n: i32,
    #[prop]
    price: f64,
    #[prop]
    order: Order,

    body: view! {
        TextBlock { text: t!("dashboard-title") }
        TextBlock { text: t!("cart-item-count", count: n) }
        TextBlock { text: t!("order-saved-at", time: order.created_at) }
        TextBlock { text: t!("item-price", price: price) }
    }
}

#[elwindui::component]
impl OrderSummary {}
```

**言語ファイル(`.ftl`、言語ごとに分離):**

```ftl
# strings/ja.ftl
dashboard-title = ダッシュボード

cart-item-count = { $count ->
    [0] カートは空です
   *[other] {$count} 点の商品
}

order-saved-at = 保存日時: { DATETIME($time, dateStyle: "medium") }
item-price = { NUMBER($price, style: "currency", currency: "JPY") }
```

```ftl
# strings/en.ftl
dashboard-title = Dashboard

cart-item-count = { $count ->
    [0] Your cart is empty
    [one] {$count} item
   *[other] {$count} items
}

order-saved-at = Saved at: { DATETIME($time, dateStyle: "medium") }
item-price = { NUMBER($price, style: "currency", currency: "JPY") }
```

- 複数形・性別などの分岐はFluentの `select` 式(`[one]`/`[other]`等、CLDRカテゴリ準拠)にそのまま委譲する。DSL側に `plural!` のような専用マクロは不要で、`t!` 一本化できる
- 日付・数値のロケール依存フォーマットもFluent組み込みの `DATETIME()` / `NUMBER()` 関数に委譲する
- RTL言語対応のため、`padding_start`/`padding_end` 等の論理方向プロパティを使う
- フォールバック規則(FluentBundleの標準的な扱いに合わせる):

```rust
#[elwindui::main]
fn main() {
    // 呼び出し元クレートの strings/en.ftl を読み込んでバンドルを初期化する。
    // `t!(..)` が評価されるより前に、一度だけ呼ぶ。
    elwindui::i18n::declare!();
    // ...
}
```

- ビルド時に `.ftl` を静的パースし、DSL内で参照している `t!("key", ...)` のメッセージIDが**全`available`言語で定義されているか**を機械的に検証する(未翻訳キーの検出)
- `t!` に渡す引数名は、対応する `.ftl` メッセージ内の `{ $引数名 }` と一致していなければ静的エラーとする

---

## 11. モジュール(import)

```rust
use components::card::Card;
use components::widgets::{StatCard, Badge};
use components::common_kit as UI;
use components::card::Card as ProductCard;
```

- Rustの `use` 構文と完全に一致させる。ビルトイン(§2)を除き、DSLが持つ独自の名前解決規則は存在しない
- 静的にimportを解決し、循環参照・未解決参照を機械的に検出できる
- `use` は対象アイテムの**実際のRustパス**へ解決される。ある型名がコンポーネント定義から参照可能なのは、
  (a) 同じファイル(=同じ実パスを持つモジュール)内でローカルに定義されている場合、または
  (b) その型の実パスを指す `use` がそのファイルにある場合、のいずれかに限る。ディレクトリ内の他の
  別のファイルに同名の型が存在するというだけでは可視にならない(ただし`docs/design/tools/codegen_design.md`が示すとおり、複数の
  定義が結局同じRustスコープに置かれる場合は、その同じスコープ内では通常の
  Rustのファイル分割同様`use`は不要)。ローカル定義でも`use`解決でもない型参照は、Rustの「見つからない
  型」エラーと同様、静的検証エラーとなる
- ViewModelの参照([`../design/runtime/state_management_design.md`](../design/runtime/state_management_design.md))も同じ規則に従う。参照側は必ずその定義が
  実際にコンパイルされる実Rustパス(`#[elwindui::viewmodel] mod foo { .. }`が実際に宣言されている
  パス、例: `crate::foo::Foo`)を`use`する
- enumの参照(§7)も同じ規則に従う——通常のRustの`use`で導入した名前をそのまま使える

---

## 12. 要素ツリーの探索と要素への注釈

### 役割分担の方針

「子要素を持つ」という性質は既存の `{}` ネスト構文がそのまま表現するため、children専用の別DSL構文は追加しない。ツリー探索の内部方式は [`../design/runtime/ui_tree_design.md`](../design/runtime/ui_tree_design.md) を参照する。

| 責務 | 担当 |
|---|---|
| 親子構造の宣言 | DSL構文(`{}` ネスト。追加構文は不要) |
| 動的生成された子要素(`if`/`for`/`match`の結果)をchildrenとして集約する規約 | DSL |
| 全要素が親子を辿れるという契約(`visual_children()`/`parent()`) | `UIElementExt`(全要素型が実装する) |
| 再帰探索アルゴリズム(`visual_tree::find_all` 等) | 共通ランタイムライブラリ(DSLとは独立に拡張・最適化可能) |
| 特定要素への後からのアクセス | `#[id(...)]` アトリビュート |

### 共通トレイト(コード生成器が自動実装)

`children()`/`id()`だけのための別トレイトは無い。全要素型が実装している`UIElementExt`がその役割を兼ねる:

```rust
trait UIElementExt: AsAny {
    fn visual_children(&self) -> Vec<Rc<dyn UIElementExt>>;
    fn parent(&self) -> Option<Rc<dyn UIElementExt>>;
    // ... 他多数(margin/alignment/measure/arrangeなど。内部方式は`docs/design/runtime/ui_tree_design.md`参照)
}
```

- `view` 内で `{}` ネストにより宣言された子要素は、`visual_children()` に含まれる
- `if` / `for` / `match` によって実行時に確定する子要素も、同じ `visual_children()` に平坦に含まれる

```rust
#[elwindui::dsl_struct]
#[derive(Clone)]
struct ButtonSpec {
    label: String,
}

#[elwindui::component(inherits HorizontalLayout)]
struct Toolbar {
    #[prop]
    show_save: bool,
    #[prop]
    extra_buttons: Vec<ButtonSpec>,

    body: view! {
        if show_save { ToolbarButton { text: "Save" } }
        for item in extra_buttons { ToolbarButton { text: item.label } }
    }
}

#[elwindui::component]
impl Toolbar {}
```

上記のように条件・繰り返しで生成された要素も、`Toolbar` インスタンスの `visual_children()` から一律に辿れる。

### 再帰探索API:`visual_tree`(共通ランタイムライブラリ、DSL非依存)

`elwindui_core::visual_tree`は、Visual Treeを調べる自由関数群を提供する。`UIElementExt`自体が既に`visual_children()`/`parent()`を持つため、木の走査そのものはこのモジュールを経由しなくても行えるが、`visual_tree`は(a) 要素と添字を引数に取る呼び出し形(`visual_tree::get_child(elem, i)`)と、(b) `UIElementExt`単体には無い型ベースの再帰収集(`find_all`)をまとめて提供する。

```rust
pub fn get_children_count(element: &dyn UIElementExt) -> usize;
pub fn get_child(element: &dyn UIElementExt, index: usize) -> Option<Rc<dyn UIElementExt>>;
pub fn get_parent(element: &dyn UIElementExt) -> Option<Rc<dyn UIElementExt>>; // UIElementExt::parentのラップ

// 型による再帰探索(該当する型の要素をすべて収集)
pub fn find_all<T: 'static>(root: &dyn UIElementExt) -> Vec<Rc<dyn UIElementExt>>;
```

- idによる文字列検索(`find_by_id`相当)は無い(次項参照)
- DSL側が保証するのは「`UIElementExt` トレイトを介してツリー全体に到達可能である」という契約のみ

### 特定要素への名前付きアクセス:`#[id(...)]`

`let` 束縛は同一 `view` 関数内でのみ有効なため、外部(Rustロジック側)から後で要素を参照したい場合は `#[id(...)]` アトリビュートを付与する。

```rust
#[elwindui::component(inherits VerticalLayout)]
struct DocumentView {
    #[prop]
    content: String,

    body: view! {
        #[id("editor")]
        let editor = TextArea { text: content };

        editor
        StatusBar { ... }
    }
}

#[elwindui::component]
impl DocumentView {}
```

- `#[id(...)]` を付けた `let` 束縛は、`{}` ネスト内で裸の識別子として(上記の`editor`のように)参照できる子要素になる
- `#[id(...)]`ごとに、その束縛の**具象Rust型をそのまま返す名前付きアクセサメソッド**(`pub fn <id>(&self) -> Rc<ConcreteType>`)が、その`view`を持つcomponent自身に生成される。ダウンキャストは要らない
- **ランタイム文字列idによる検索は意図的に提供しない**。名前付きアクセスは`#[id(...)]`に統一し、コンパイル時に静的に解決する

### 共通属性:`#[routed]`(ルーティングイベント)

コールバック型フィールド(`fn()`等)には`#[routed]`アトリビュートを付けられる。付けたイベントは
発生元の要素から祖先へバブルする。対象は`Button`の
`on_click`のような入力系イベントに限られ、`TabView`の`on_select(usize)`のような
ウィジェット固有の型付きペイロードを持つコールバックはルーティング対象外(直接配線)。

```rust
#[elwindui::component(inherits NativeControl)]
struct Button {
    #[routed]
    on_click: fn(),
}

#[elwindui::component]
impl Button {}
```

配送は発生元からancestorへ順に進み、`RoutedEventArgs.handled`が`true`になった時点で停止する。
`for`などで動的に構築された要素も、同じlogical parent chainに従って配送される。
`on_key_down`、`on_key_up`、`on_text_input`はbubbleし、`on_got_focus`、`on_lost_focus`は
対象要素へ直接配送する。treeとinputの内部構造は
[`ui_tree_design.md`](../design/runtime/ui_tree_design.md)と
[`input_focus_design.md`](../design/runtime/input_focus_design.md)を参照する。

### 要素使用箇所への注釈:`#[shortcut(...)]`(キーボードショートカット)

`#[routed]`が**フィールド宣言**(全インスタンス共通の配線方式)に付くのに対し、`#[shortcut(...)]`は
`Button { ... }`という**要素の使用箇所**に付く注釈である——ショートカットは本質的にインスタンスごとの
決定(「このSaveボタンだけ`Ctrl+S`」)であり、`Button.on_click: fn()`という共有宣言
には付けられないため。構文上は`#[id(...)]`(前項)と同じ「要素の`{}`本体内で特定の行の直前に書く注釈」
という位置づけだが、`let`束縛ではなく通常の`属性名: 値`という属性行の直前に書く点が異なる。

```rust
#[elwindui::component(inherits ContentControl)]
struct SaveButton {
    body: view! {
        Button {
            text: t!("notepad-menu-save")
            #[shortcut("Ctrl+S")]
            on_click: save_document()
        }
    }
}

#[elwindui::component]
impl SaveButton {}
```

`#[shortcut(...)]`が付けられるのは、イベント引数を持たない`#[routed]`なフィールド(`on_click`等)のみ。
ショートカットはイベント引数なしでイベントを発生させる。
`on_tapped`/`on_key_down`のようにイベント引数を持つイベント(宣言型が`fn(T)`、
またはハンドラーが引数を取るクロージャ)に付けるとコンパイルエラーになる。ショートカットで操作させたい
Controlは、引数なしの`#[routed]`イベント(例:`on_toggle: fn()`)を宣言し、使用箇所でそれに付ける。
`winui3: "..."`と`appkit: "..."`でbackend別の表記を指定でき、`scope: local`は登録範囲を
対象subtreeへ限定する。共通表記の`Ctrl`はmacOSでは`Cmd`へ変換する。登録と配送の内部構造は
[`input_focus_design.md`](../design/runtime/input_focus_design.md)を参照する。

---

## 13. 静的検証ルール一覧

コンパイラ/リンタが実行前に検出すべき項目:

1. `#[param]` フィールドの初期化式にリアクティブなprop/state/computed/bindable owner参照が出現 → エラー
2. `#[param]` フィールドの初期化式に非純粋関数(`now()`, `random()` 等)が出現 → エラー(`env::*` は例外)
3. `#[computed]` フィールドへの外部代入 → エラー
4. enum値の裸文字列直書き(完全修飾でない参照) → エラー
5. `match` におけるenumメンバーの網羅漏れ(`_ =>` なし) → エラー
6. 制約(`#[range]`, `#[step]`, `#[length]` 等)付きフィールドへのリテラル値代入が制約違反 → ビルド時エラー。動的値の扱いは§6を参照
7. (欠番 — `once` 宣言の廃止に伴い、`external::*` を許可する場所自体が無くなったため)
8. importの循環・未解決パス → エラー
9. (欠番 — `native!` / `target::backend()` 構文の廃止に伴い不要)
11. `on_mount`/`on_update`/`on_unmount`を含むあらゆる実行contextで`#[param]`フィールドの再代入相当の操作が行われている → エラー([`ui_tree_design.md`](../design/runtime/ui_tree_design.md)参照。paramの不変性は生涯を通じて保証される)
12. owner path(§9)の検証 → エラー: 参照先の`viewmodel`/`store`に存在しないproperty、`型パス::instance()`の型が`store`でない、`<=>`のtargetが読み取り専用property(`#[computed]`/`#[async_computed]`等)・`?`を含むowner path・`Rc`でない束縛、中間propertyが`Rc<U>`/`Option<Rc<U>>`でない連鎖、`if let`/`match`の非対応パターン(§5)、束縛名の衝突。参照先の型が外部crateやalias経由の場合は、rustcの型エラーとして検出される
13. `store`/`viewmodel`フィールドへの`#[param]`側からの直接参照(`#[bindable]`/`#[environment]`を起点とするowner path、`型パス::instance()`形、optional chainingを含む) → エラー(`docs/design/runtime/state_management_design.md`、`docs/agents/codegen.md`参照。store/viewmodelはViewのリアクティブ属性式または明示的な`<=>`から参照する)
14. (欠番 — 0.1.0には`NavigationHost`固有の構文がないため不要)
15. (欠番 — `native!` / `target::backend()` 構文の廃止に伴い不要)
16. `#[animation(animation = ..., value = ...)]` は `animation_spec.md` が定義する AST メタデータとして検証し、`value` は許可された bare trigger field のみ受理する。`#[transition(...)]` は dynamic UIElement child の supported visual collection に限り受理し、static/non-UIElement collection entry はエラー。未実装の `KeyframeAnimation` 構文は受理しない → エラー
17. `Effect`(`docs/specs/ui_spec.md`参照)のパラメータが対応バックエンドでサポートされない組み合わせ(例:GTK4未対応のエフェクト種別)である場合 → 警告(該当バックエンドではフォールバック描画に切り替わる旨を明示)
18. (欠番 — アクションはRustの`impl`ブロックの`fn`として自動検出されるため、対応する型検査が存在しない)
19. `viewmodel`定義内に`view`ブロック、またはビルトイン要素(`Row`/`Text`等)への直接参照が存在する → エラー(`docs/design/runtime/state_management_design.md`参照。ViewModelは表示ロジックを持たず、MVVMのV/VM分離を静的に強制する)
20. `#[async_computed]` が `viewmodel`/`store` 以外(通常の`component`のprop等)に付与されている → エラー(`docs/design/runtime/state_management_design.md`参照。非同期状態はVM/Model層に閉じ込める)
21. (欠番 — ElwindUIは宣言的なundo/redo(`#[undoable]`)を提供しないため。必要であればアプリ側がhostレベルの仕組みに自分で配線する)
22. (欠番 — Themeがtoken/variantモデルからEnvironment上のPresetモデルへ再定義されたことに伴い(#96)、`tokens{}`/`variant`ブロック自体が存在しなくなったため不要)
23. (欠番 — 0.1.0には`VirtualList`固有のkey/reorder契約がないため不要)
24. `on_foreground`/`on_background`/`on_terminate`(`docs/design/runtime/ui_tree_design.md`)が、アプリのエントリポイント(ルート)コンポーネント以外で宣言されている → 警告(OSレベルのライフサイクルは単一箇所への集約を推奨)
25. コールバック型のフィールドで `Rc<dyn Fn(...)>` / `Box<dyn Fn(...)>` のような型消去表現を直接使用している(`fn(...)` 糖衣構文を使っていない) → エラー(4章「コールバック型フィールド」参照)
26. `template_view!(|alias: Target| { ... })`の`Target`が`ControlExt`を実装しない(`NativeControl`を含む) → エラー
27. `body`と`template`を同じcomponentに宣言する → エラー。`body`は通常composition、`template`はtyped default ControlTemplateであり、どちらか一方だけを使う。
28. `template: template_view!(|alias: Self| { ... })`をControl-derivedでないcomponentに宣言する、component defaultのtargetに`Self`以外を指定する、またはControl-derived componentのvisual chromeを`body: view!`で宣言する → migration guidance付きエラー
29. `#[component(template = key)]`を使用する → `template: template_view!(|alias: Self| { ... })`と`EnvironmentContext::set_control_template::<Target>(...)`への移行案内付きエラー
30. standalone `template_view!(|alias: Self| { ... })`を使用する、またはtemplate body内で宣言済みparent aliasをlocal bindingとしてshadowする → エラー
31. templateが複数の`ContentPresenter`を含む、またはdynamic region内に`ContentPresenter`を含む → エラー
32. `#[shortcut(...)]` が `#[routed]` でない属性に付与されている → エラー(12章「`#[shortcut(...)]`」参照。`on_click`等のコールバック属性以外に付けても意味を持たない)
32. `#[shortcut(...)]` がイベント引数を持つイベント(`on_tapped`/`on_key_down`等、宣言型が`fn(T)`、またはハンドラーが引数を取るクロージャ)に付与されている → エラー(ショートカットはイベント引数なしでイベントを発生させるため)
32. `#[shortcut(...)]` に指定されたキー表記(修飾キー名/キー名)が不正 → エラー(`docs/design/runtime/input_focus_design.md`参照)
33. `elwindui::core::graphics::Brush`/`Color`(または`Option<..>`)型のフィールドへ文字列リテラルを代入する場合(例: `Rectangle { fill: "#3a3a3c" }`)、その文字列が`"#rrggbb"`/`"#rrggbbaa"`(`#`省略可)のいずれの形式にも一致しない → エラー。`if`/`match`の枝、`once!(..)`、`Some(..)`の中の文字列も調べ、エラーはその文字列の位置に出る(動的な`String`式には適用されない——`Brush`/`Color`型の値を直接渡す必要がある)。`foreground`/`background`/`fill`/`stroke`は`BrushStyle`も受け付け、effective Environmentから解決する。
34. `#[environment(...)]` が同一フィールドの `#[param]`/`#[prop]`/`#[state]`/`#[bindable]` と併用されている → エラー(4章「`#[environment(name)]`」参照)
34. `#[environment(name)]` の `name` が、解決可能な `#[elwindui::environment_key]` 定義または組み込みEnvironment Key名(Semantic Style Key、`theme_environment_spec.md`§7、`appearance`、同spec§6a、または`popup_dismiss`、同spec§2)を持たない → エラー。bare識別子(同一crate内解決または組み込みKey fallback)の場合はElwindUIの`compile_error!`、完全修飾クレートパス(Issue #129、クレート境界を越えた解決)の場合は`rustc`の「マクロが見つからない」エラーになる(`docs/design/tools/environment_key_macro_design.md`参照)。
35. `EnvironmentScope { key: value .. }` の `key` が、解決可能な `#[elwindui::environment_key]` 定義または**書き込み可能な**組み込みEnvironment Key名(Semantic Style Key、`theme_environment_spec.md`§7、および`appearance`、同spec§6a——ルール34の読み取り専用集合とは別で、`popup_dismiss`を含まない。4章「`#[environment(name)]`」の書き込み側解決規則を参照)を持たない、または `value` の型がそのKeyの `Value` 型と一致しない → エラー(5章「`EnvironmentScope`」参照)。名前解決エラーの種類はルール34と同じく、bare/完全修飾の別で決まる。`value`の型不一致はどちらの形式でも常に通常の`rustc`型エラー。`popup_dismiss`を`EnvironmentScope`で上書きしようとした場合は、書き込み可能な集合に含まれないため、bare識別子の「未解決」と同じ`compile_error!`となる。
36. `#[elwindui::theme] struct Name { #[theme(value = ..)] field: Type, .. }` の `field` の識別子が、解決可能な `#[elwindui::environment_key]` 定義または**書き込み可能な**組み込みKey名を持たない → エラー(`docs/specs/theme_environment_spec.md`§2/§3/§4/§7参照。ルール35の`EnvironmentScope`と同じ書き込み側解決規則——`#[environment(name)]`の読み取り側解決規則とは異なり、`popup_dismiss`は含まない)
37. `view! { .. }`(deferred view、本章「`view! { .. }`を属性値とする糖衣構文」参照)が代入されるフィールドが`ViewFactory`/`Option<ViewFactory>`型でない、または`TwoWay`/`once!(..)`で代入されている → エラー(deferred viewはOneWayの一方向構築のみ許可する。書き戻し先が存在せず、`once!`のような構築時一回評価とも意味的に異なる——実際の評価は宣言時ではなく用途が定める時点まで遅延される)
38. `mount_override`/`unmount_override`という名前の`fn`をユーザーが`#[overrides]`(またはそれ以外の形)で定義している → エラー(この2つはフレームワークが予約する名前である。同じ目的には`on_mount`/`on_unmount`を使う。`docs/design/runtime/component_lifecycle_design.md`§4i参照)
39. `elwindui::new!(Type(...))`のnamed constructionで、引数が`name: expr`形式でない、同じfieldを重複指定する、requiredな`#[param]`/`#[bindable]`を省略する、未知fieldまたはwritableでないfieldを指定する → 静的エラー。引数は通常のRust式として扱う。位置引数、`=`形式、children/dynamic/binding構文は許可しない。
40. componentが自分のフィールド・`#[id]`要素のために生成するアクセサ(`field()`/`set_field()`/`id()`)の名前が、`inherits`した基底classのメソッド(祖先classのものを含む)と同じ → エラー(Issue #360)。生成アクセサはcomponent自身のメソッドなので、同名の継承メソッドを黙って隠してしまう——例えば`inherits Window`のcomponentに`#[state] show: bool`を置くと`window.show()`はウィンドウを表示せずフィールドを読むだけになる。基底classは別crateにあってもよい。エラーは該当するフィールド名(`set_field`ならその`field`)または`#[id("…")]`の文字列を指す

## Animationとtransitionの修飾

`#[animation(animation = Animation::..., value = field)]` は通常の UI
property ではなく、依存式を囲む scoped transaction metadata である。
初期 mount は暗黙に animation せず、nested scope は innermost scope を
優先し、無関係な sibling を再評価・animation しない。

`#[transition(...)]` は `if`、`match`、`for` が所有する literal
`UIElement` child にだけ付与できる。具体的な control 名ではなく、
子の置き場所が visual な `UIElementCollection` かどうかで検証する。

---

## 14. 全体サンプル

```rust
use components::slider::Slider;

#[elwindui::dsl_enum]
enum Orientation {
    Horizontal,
    Vertical,
}

#[elwindui::component(inherits VerticalLayout)]
struct VolumeControl {
    #[param(default = Orientation::Horizontal)]
    orientation: Orientation,

    #[state(default = 50.0)]
    volume: f32,

    #[computed(expr = volume.to_string() + "%")]
    label: String,

    body: view! {
        let slider = Slider { value <=> volume };

        match orientation {
            Orientation::Horizontal => {
                HorizontalLayout { slider, TextBlock { text: label } }
            }
            Orientation::Vertical => {
                VerticalLayout { slider, TextBlock { text: label } }
            }
        }
    }
}

#[elwindui::component]
impl VolumeControl {}
```

---

# 付録A. component宣言レベルの属性

`component`宣言の直前に、`inherits`の有無に関わらず0個以上任意の順序で書ける4つの属性(`enum`/`viewmodel`/`view`には付けられない)。

- **`#[sealed]`** — このコンポーネントを`component X inherits Y`の`Y`(継承元)として指定できないようにする。具象的な末端形状(`Rectangle`/`Ellipse`/`Path` — 継承したければ合成可能な`Shape`を使う)や、そもそも継承先を持たないネイティブ末端要素(`Button`/`TextArea`/`TabView`/`TabViewItem`)に付与する。
- **`#[abstract]`(Rust形式:`#[abstract_]`)** — componentを`view`内で直接instantiateできなくする。`inherits`先には指定できる。唯一の例外として、descendant自身が名指ししたabstract baseを、そのdescendantの`view`ルートとして構築する形を許可する。abstract componentには公開constructorを生成しない。
- **`#[text_style]`**([`text_style_spec.md`](text_style_spec.md)) — 共通text-style propertyをcomponentへ追加する。同名fieldを自前で宣言したcomponentへの付与は静的エラーとなる。共有基底で宣言したpropertyはdescendantから利用できる。
- **`#[content(field_name)]`** — ある要素の`view`本体に「属性名を書かない裸のネスト子要素」(`Type { .. }`を`name: value`形式でなく直接`{}`内に書く)を渡した際、それがどのフィールドに束縛されるかを明示する。scalar fieldはちょうど一つのchildを受け取り、collection fieldは記述順にchildを受け取る。例:`MenuBarItem`は`#[content(submenu)]`を宣言しており、`MenuBarItem { text: "File", Menu { .. } }`の`Menu { .. }`は`submenu`フィールドに束縛される(`Window`/`ContentControl`/`TabViewItem`の`content`フィールドも同様に`#[content(content)]`を宣言している)。派生component自身の`#[content(...)]`は、継承した指定を置き換える。`field_name`は実在するフィールド名でなければならず(静的検証)、componentにつき最大1個。裸のネスト子要素があるのに実効`#[content(..)]`(または専用の children/items surface)が無いcomponentにそれを渡すのは静的診断になる。この属性はビルトイン限定ではなく、ユーザー定義コンポーネントでも使える。`#[content(field_name, lazy)]`と書くと、直下の`for`を遅延させる(§5「遅延`for`」)。`Vec<Rc<dyn UIElementExt>>`のcollection fieldにだけ指定でき、fieldには`for`1つにつき1つの代理要素が入る。

`#[sealed]`/`#[abstract_]`はユーザー定義componentでも利用できる。`#[text_style]`はtext-style owner contractを実装するcomponentで利用する。

---

> 標準UI要素は [`ui_spec.md`](ui_spec.md)、text styleは [`text_style_spec.md`](text_style_spec.md)、graphics valueは [`graphics_spec.md`](graphics_spec.md)、OS serviceは [`platform_spec.md`](platform_spec.md) を参照。内部実装は [`../design/README.md`](../design/README.md) から対象designを選ぶ。
