# ThemeとEnvironmentの実装設計

関連仕様: [`../../specs/theme_environment_spec.md`](../../specs/theme_environment_spec.md)。

ThemeとEnvironmentは別の関心事である（`theme_environment_spec.md` §2と§3、Issue #84/#96）。ただし#96以降、ThemeはEnvironmentを*使って*定義される。Themeの唯一の仕事は `EnvironmentContext::set` を呼ぶこと（`## Theme` を参照）であり、自身の実行時の状態を所有しない。この文書が両者の内部を別の節に分けているのは、責務が異なるためであり、型を共有しないためではない。`docs/agents/codegen.md`/`class-model.md` の不変条件は両方に適用される。

## Theme

Themeは、以下の「Environmentの上のPreset」モデルに従う（Issue #96）。これは、独自の実行時handleを持つ、以前のtoken・variantのモデルを置き換えた。以前のモデルは何も残っていない。

### Themeは実行時の参照の仕組みではなくPresetである

Themeは、Environmentと並ぶ2つ目の解決の仕組みではない（`theme_environment_spec.md` §3）。`EnvironmentContext::set` の呼び出しのまとまりである。

```rust
pub trait Theme {
    fn apply(&self, env: &crate::environment::EnvironmentContext);
}
```

`crates/elwindui-core/src/theme.rs` は、このtraitに加えて、Semantic Styleの `BrushStyle`、`ResolvedValue<T>`、frameworkのEnvironment Key（Issue #97）を含む。`EnvironmentContext` と別の `EnvironmentOverrides` 型はない。仕様の例示である `fn apply(&self, env: &mut EnvironmentOverrides)` は、この点では規範ではない。`EnvironmentContext::set` は、Presetが直接呼ぶのにちょうど合う形をすでに持つ。`&self` を取る（内部可変のcell）ため、Themeの `apply` はcontextの排他的な借用を必要としない。*同じ*contextに別のThemeを再適用すると、既存のcellをその場で変更する。このため、実行時のThemeの切り替えは、追加の仕組みなしに、すべての生存中の購読者に届く（後述の「変更の伝播」を参照）。

### `#[elwindui::theme]`

```rust
#[elwindui::theme]
struct OceanTheme {
    #[theme(value = Brush::Solid(Color::rgb(0, 166, 200)))]
    tint: Brush,
}
```

は、Rustだけのfrontendである（`elwindui-codegen/src/theme_frontend.rs`。`environment_frontend.rs` の形を踏襲し、`#[elwindui::environment_key]` と同じく、DSL/`view!` のparserには入らない）。`#[theme(value = expr)]` のフィールドごとに、frontendはまず、フィールド自身の識別子を `component_frontend::lookup_same_crate_environment_key` で解決する。利用者のKeyがなければ、Issue #97の固定の意味名を、対応するframeworkのKeyへ静的に解決する。それ以外の解決できないフィールド名は、実行時ではなくmacro展開時のエラーである。これは、`#[environment(name)]` 自体に対する `dsl_spec.md` §13 規則34/35の扱いと一貫する。実行時の文字列キーによるfallbackは導入しない。

macroは、解析したstructのフィールドをすべて捨て（以前の `theme_definition` macroのフィールド一覧と同じく、schemaとしてだけ使う）、サイズ0のmarkerのstructと `Theme` のimplを出力する。

```rust
pub struct OceanTheme;

impl elwindui::core::theme::Theme for OceanTheme {
    fn apply(&self, env: &elwindui::core::environment::EnvironmentContext) {
        env.set::<TintEnvironment>(Brush::Solid(Color::rgb(0, 166, 200)));
    }
}
```

`env.set::<KeyType>(expr)` 自体が、フィールドの型の検査である。`#[theme(value = ..)]` の式の型が、解決したKeyの `Value` と一致しなければ、その呼び出し箇所での通常のrustcの型エラーになる。このため、frontendが型の適合を重ねて検証する必要はない。

### アプリケーションの境界: `application_environment()`

Themeは、アプリケーション全体が観察するcontextに適用しなければならない。`EnvironmentContext::root()` は常に無関係な新しい状態を割り当てるため、`crates/elwindui-core/src/environment.rs` が、1つの永続的なrootを提供する。

```rust
/// The process's single persistent root `EnvironmentContext`. Lazily created once per thread,
/// then reused — unlike `EnvironmentContext::root()`, which always allocates an unrelated new
/// state. A `Theme::apply` call against this context is what a whole application observes.
pub fn application_environment() -> EnvironmentContext;
```

生成componentの `mount()` は、`application_environment()` を直接呼ぶ。これは、`startup()` からも、後のどのイベントのcallbackからも同じように呼べる、決定的な通常の関数であり、入るべき暗黙の状態はない。アプリケーションは、任意の時点で `SomeTheme.apply(&elwindui_core::environment::application_environment())`（または、facadeのpathである `elwindui::core::environment::application_environment()`）を呼んでThemeを適用する。通常は `startup()` の前か中で1回、その後、切り替えるためにclick handlerから再び呼ぶ。

### 以前のモデルからの範囲の縮小（受け入れ済み、2026-08-13）

以前のThemeモデルの2つの機能は、意図的にPresetモデルに**含めない**。

- **WindowごとのThemeのoverrideはない。** `Window.content` は構築済みの値である。Window単位のoverrideを適用できる時点では、content自身の `#[environment(name)]` のフィールドが、すでに別のcontextに対して解決されている可能性がある。部分木のoverrideは、代わりに `EnvironmentScope` で書く。
- **native controlの既定の外観への自動のstyle付けはない。** native controlは、自身のプラットフォームの既定の外観で描画する。アプリは、`appearance` で明暗の外観を選び（「nativeの外観」を参照）、個々の意味的なBrushプロパティを明示的に設定する。

### 変更の伝播（Change propagation）

Themeの切り替えは、`application_environment()` に対する `EnvironmentContext::set` の呼び出しにすぎない。このため、Environment自身の、キーごとの購読者の仕組みをそのまま再利用する（後述の `## Environment` の「変更の伝播」を参照）。再実行するのは、overrideされたキーを読む、生存中の `#[environment(name)]` フィールドを持つcomponentだけである。Theme単位のrevision counterや `ThemeChangeImpact` の分類は別に持たない。Environmentの、より粒度の細かいキーごとの通知が、2つ目のinvalidationの仕組みを重ねなくても、すでにちょうどこれを提供する（`theme_environment_spec.md` §36のメモリ方針「必要なControlだけStyle参照」）。

### 検討した代替案（Alternatives considered）

- **`Theme::apply` のための別の `EnvironmentOverrides` 型**（仕様の例示 `fn apply(&self, env: &mut EnvironmentOverrides)` に文字どおり合わせる）: 不採用。`EnvironmentContext::set` はすでに `&self` を取るため、`&mut` を取る2つ目の型を導入しても、挙動上の利点のない変換層が増えるだけである。`## Environment` の節の「検討した代替案」が、`EnvironmentContext::current()`/`enter()` と、仕様の、コンストラクタに渡していく例示との関係ですでに記録しているのと同じ、規範でない例示の状況である。
- **Themeの型ごとにvariantのenumを持つ形を維持する**（以前の `ThemeFactory::Variant`/`ThemeController::set_variant`）: 不採用。仕様のPresetモデルにvariantの概念はない。名前付きの外観（`OceanTheme`、`SolarizedTheme` など）は、それぞれ独立した `#[elwindui::theme]` の型・インスタンスであり、「切り替え」は、1つの型の中のvariantの選択ではなく、同じ `EnvironmentContext` に別のインスタンスを適用することである。このほうが明らかに単純であり、`ThemeFactory` に相当するtraitも不要である。
- **#97/#98が入るまで、`SystemTheme` のfallbackの連鎖の仕組みを（削除したDSLからは公開せずに）内部で動かし続ける**: 不採用。利用者の明示的な決定（2026-08-13）により、完全かつ即時の削除を選んだ。前述の「範囲の縮小」を参照。

## Semantic Style

Issue #97は、静的なDSL → Environment → 具体的なプロパティという、限定した経路を追加する。取り除いたThemeのtokenのruntimeを作り直すことも、汎用のBinding APIを導入することもない。

### 型とframeworkのキー

`crates/elwindui-core/src/theme.rs` が、`BrushStyle` と汎用の `ResolvedValue<T>` を所有する。どちらも、graphicsの基本要素ではなく、意味的な外観の解決を記述するためである。`BrushStyle::Value(Brush)` が具体的な終端である。意味的な役割は、それぞれ1つの、公開のサイズ0の `EnvironmentKey<Value = BrushStyle>` に対応し、その既定値は `BrushStyle::PlatformDefault` である。

コード生成器は、frameworkの11個の名前（`primary`、`secondary`、`tertiary`、`foreground`、`background`、`window_background`、`tint`、`selection`、`separator`、`placeholder`、`link`）の、コンパイル時の固定の表を持つ。同じcrateの利用者の宣言を最初に参照し、見つからない場合だけ、この表を使う。`#[environment(name)]`、`EnvironmentScope`、`#[elwindui::theme]` は、すべてこの解決関数を共有する。生成したRustは具体的なKeyの型を名指しするため、実行時の参照に文字列は残らない。

`BrushStyle::resolve` は、有効な `EnvironmentContext` を通じて別名をたどる。固定長の、役割のbitsetが、割り当てなしに役割の繰り返しを検出し、循環は `ResolvedValue::PlatformDefault` に解決する。`Value(Brush)` と `PlatformDefault` は直ちに終わる。

`core::theme::platform_prefers_dark()` は、対になる外観の問い合わせである。backendは、docに現れない `set_platform_appearance_provider` のhookを通じて登録する（AppKit: アプリの `effectiveAppearance` を、AquaとDarkAquaのうち最も合うものに照合する。WinUI 3: 強制した `appearance`、または `System` では、`UISettings` の背景色から読むOSのアプリmode）。プラットフォームのforegroundのままにした文字とglyphは、プラットフォームの動的な色で描かれ、その色を表す具体的な値はない。このため、それに合わせる必要のある自前描画のchrome（customのtabの色一式）は、text backendの固定の既定foregroundから推測せず、これに問い合わせる（Issue #347）。

`core::theme::platform_accent_color()` は別の問い合わせであり、解決の段階ではない。`resolve` は、引き続き `PlatformDefault` を具体化しない。backendは、`init()` の中で、docに現れない `set_platform_accent_provider` のhookを通じて登録する（WinUI3は `UISettings` のaccent、AppKitはsRGBの `controlAccentColor`）。`Primary` が未設定でも見える必要がある、frameworkの自前描画のchrome（Dockingの選択中・targetのchrome、customのtabの選択中のmarker）が、これをfallbackとして使う。読むのは、そのchromeを作るとき、またはrefreshするときである。

### BrushプロパティのCodegen

意味的なBrushを受け付ける範囲は、既存の `foreground`、`background`、`fill`、`stroke` のDSLプロパティに、意図して限定する。この能力は、綴りから推測せず、プロパティの隣で宣言する。通常のclassのプロパティは `#[prop(semantic_brush, ..)]` を使い、`#[text_style]` は、注入する `foreground` のフィールドをsemantic brush対応とする。同じcrateの `TypeInfo` は、この印を保持する。crateをまたぐ組み込みの使用では、能力の問い合わせと値の適用の両方を、`__elwindui_props_{Name}!(@is_semantic_brush ..)` / `@set_with_environment` に委ねる。このため、`fill` や `foreground` という名前の、無関係な利用者のプロパティは、宣言した型とsetterの意味を保つ。

具体的なRustのsetterは、`Option<Brush>` の形のままである。構築時とresync時に、生成コードは、印の付いたプロパティの作者の式だけを `Into<BrushStyle>` で変換し、ノードの有効なmount時のcontextに対して解決する。`ResolvedValue::Value` なら既存のsetterを、`PlatformDefault` なら既存の `@clear`/`clear_*` の経路を呼ぶ。`From<Brush>`、`From<Color>`、`From<&str>` が、既存の具体的なDSLの形式を維持する。

`EnvironmentScope` のmarkerが派生したcontextは、生成した `OnceCell<EnvironmentContext>` に保持する。このため、後の意味的なresyncは、componentの外側のcontextではなく、同じscopeを使う。componentの依存が変わると、子のプロパティのresyncの前に、scopeのoverrideの式を再実行する。

### 変更の伝播と生存期間

計画したviewに意味的なBrushプロパティを1つ以上含むcomponentは、frameworkの意味的なKeyについて、重複を除いた購読の集合を1つ、自身のmountのcontextに設置する。通知は、componentの既存のweakな自己参照を強くし、生成した `resync` を呼ぶ。その後、各意味的なプロパティが、保持した有効なcontextに対して解決する。componentが解放されると、既存の `__property_changed_subscriptions` の所有が、これらのlistenerを取り消す。意味的なBrushプロパティのないcomponentは、listenerを割り当てない。

### backendの境界

#97がbackendのAPIを追加することはない。nativeのプロパティは、toolkitの外観を復元する `clear_*` の経路をすでに公開している。自前描画のforeground・background・fill・strokeは、既存の継承、透明、または塗りなしの既定値へ解除する。Coreが、`PlatformDefault` のためにプラットフォームの色を作り出すことはない。

### テストの方針

- Coreの単体テストは、具体的な解決、既定値、別名の連鎖、循環を対象とする。
- codegenのテストは、frameworkのKeyへの静的なfallbackと、意味的な設定・解除の出力を対象とする。
- facadeの統合テストは、`TextBlock.foreground`、layout・nativeの `background`、shapeの `fill`/`stroke` を、Theme・Environmentの変更と `EnvironmentScope` を含めて、コンパイルして実行する。
- 具体的なBrush・Color・文字列の既存のテストは、互換性の証拠として変更しない。

## nativeの外観（Issue #370）

`theme_environment_spec.md` §6a。`Appearance` と、frameworkのキー `AppearanceEnvironment` は、`crates/elwindui-core/src/theme.rs` にある。codegenは、修飾なしの名前 `appearance` を、読み取りと書き込みの両方について（`component_frontend::lookup_builtin_appearance_key`）、同じcrateの利用者のキーとSemantic Styleのキーの後に解決する。このため、Themeは、他のpresetの値と同じようにnativeの外観を運ぶ。

Coreは、この値を解釈しない。`observe_application_appearance`（隠しのbackendのhook）は、アプリケーションのEnvironmentの現在値でbackendの適用関数を呼び、変更のたびに再び呼び、listenerを所有する `Subscription` を返す。観察するのはアプリケーションのEnvironmentだけである。このため、派生したcontextに書いた値は読めるが、nativeへの効果はない。部分木の外観には、nativeの起点となる要素が必要であり、`EnvironmentScope` は、意図してそれを作らない。

AppKitでは、強制した外観が `NSApp.effectiveAppearance` も変える。`platform_prefers_dark()` のproviderはこれを読む（#347）。これは意図した、仕様で定めた挙動である（§8）。自前描画のchromeの色一式は、同じ有効な外観に対して解決される、動的なlabelの色に合わせなければならない。所有者は、providerをOSの設定に固定するのではなく、この方式を選んだ（PR #372のreview）。

実行時の追従（Issue #370）: 最後に公開した `platform_prefers_dark()` の値は、framework内部のアプリケーションEnvironmentのキー `PlatformAppearanceKey` である（DSLからは解決できない）。

- **通知:** backendは、`appearance` を適用した後と、OSのアプリmodeが変わったときに、隠しhookの `notify_platform_appearance_changed()` を呼ぶ。このhookは、providerに再び問い合わせ、値が異なるときだけキーに書き込むため、変化のない通知は何も再描画しない。
- **購読:** `observe_platform_appearance` がそれを購読する。`CustomTabView`（項目、strip、glyphへ連鎖する）と `CustomGridSplitter` は、mountで購読し、unmountで解放する。`DockingControl` が保持するchromeは、変更ごとに1回refreshする。Themeが作者として与えた具体的な色が、この値を参照することはない。
- **外観だけの通知の入口:** 明示的なThemeのrefreshとは別の、独自の入口を持つ。`CustomTabView::refresh_appearance`（項目と、閉じる・pin・追加のボタンへ連鎖する）、`CustomGridSplitter::refresh_appearance`、`RuntimeRealization::refresh_appearance`（自動非表示のpopupとgroupの見出し。tab viewは自身で追従するため、二重にrefreshするものはない）である。それぞれ、foregroundが、意味的な別名を通じて `PlatformDefault` に解決されるかどうかで制御する。具体的なforegroundでは何もしない。対象となるときは、その場で色を変える。色一式は、分類が変わったときだけ変わる。glyphは `IconSourceElement` を保ち、新しい `IconSource` を得る（同じサイズなので、描画だけを無効にする）。子を消すことも、追加することもない。`DockingControl` の `RuntimeThemeSignature` は、もう外観を運ばない。
- **アプリ向けの公開API:** `observe_platform_appearance` は、アプリに公開する。`follow_system_theme(light, dark)` は、その上に作る。追従はアプリケーションごとに1つであり、generationが、古いhandleとcallbackを防ぐ。再入しない単一の実行処理がこれを担う。適用の実行中に行われた要求（有効な外観の変更、またはThemeの内側からの置き換え）は、保留の印を付けるだけである。その後、追従が置き換えられたか、有効な値が動いた場合、実行処理は、最新の追従で1回繰り返す。このため、適用が入れ子になることはなく、Themeのコードをまたいで借用を保持することもない。
- **適用の順序:** 各適用は、まず強制した `appearance` を解除し、次に `platform_prefers_dark()` を読み、アプリケーションのEnvironmentに対する、scope付きでunwindにも安全な `EnvironmentContext::filter_writes::<AppearanceEnvironment>()` の下で、対応するThemeを適用する。このため、Theme自身の `appearance` の書き込みは、強制値を公開する前に捨てられる。通常の `Theme::apply`、派生したcontext、同名の利用者のキー（別の型）には影響しない。
- **採用しなかった代替案:** 適用後の解除は採用しなかった。Environmentの書き込みは同期的に通知するため、一時的に強制した外観を公開し、backendの通知を通じて再帰する可能性がある。ほかに、polling（起床の回数、遅延）、frameworkによる暗い色の導出（Themeはアプリの作者が書く）、controlの作り直し（保持したcontentを作り直すことはない）、WinUIの `ActualThemeChanged` だけを使う案（OSが変わっても、強制したrootでは発火しない）も採用しなかった。

backendの対応付け: WinUI 3は、themeのrootの `FrameworkElement.RequestedTheme` に書く（`winui3_backend_design.md` の「Themeとtext」を参照）。AppKitは `NSApp.appearance`（`nil` / Aqua / DarkAqua）に書く。GTK4には、まだ対応付けがない。

採用しなかった代替案: demoだけの変更（すべてのアプリに不一致が残る）、明示的な `foreground` をnativeのすべての視覚状態に優先させる案（WinUIの意味ではない）、命令的な別の `set_appearance()`（Themeのpresetが運べない）。

## Environment

### Context

`EnvironmentContext` は、`EnvironmentKey` ごとに1つの、型付きの項目の集合を保持する、小さな `Clone`（`Rc` に基づく）のhandleである。各項目はreactiveなcellである。`derive()` が作るcontextは、overrideしないすべての項目を `Rc` のidentityで親と共有し、呼び出し側がoverrideするキーにだけ新しいcellを割り当てる。アプリケーションとWindowの関係における `ThemeContext` の「変更せず派生する」規則を踏襲するが、context単位ではなくキー単位である。

参照は、`EnvironmentKey::Value` の型で行い、キーの `TypeId` を通じて解決する。文字列をキーとする経路はない（`theme_environment_spec.md` §2、`dsl_spec.md` §4/§8）。

`application_environment()`（Issue #96で追加。`## Theme` を参照）は、「すべてのcontextは、それを派生したものが作り、所有する」ことに対する、プロセスの生存期間を持つ唯一の例外である。遅延して初期化する、threadローカルの永続的なrootであり、呼び出しのたびに割り当て直さず、再利用する。すべての生成componentの `mount()` がこれを直接呼ぶ（Issue #80のCI-6。暗黙の `.enter()` やthreadローカルのstackは関与しない）。このため、自然な親Componentのないイベントのcallbackからのものを含め、アプリケーションのどこでの構築も、これに適用したoverrideを観察する。この節の他の内容は、これによって何も変わらない。通常の `EnvironmentContext` であり、アプリケーション（またはTheme）が意図して対象にできる、よく知られた安定したidentityを持つだけである。

### 解決とcomponentとの統合（Resolution and component integration）

**Environmentの解決は、構築時ではなくmount時である**（2026-08-13に改訂、Issue #80の、Componentの構築・mount・buildのlifecycleのrefactoringのCI-5。この節が前提とするlifecycleモデルの全体は `component_lifecycle_design.md` §4/§4a/§4dを参照。後述の「検討した代替案」に記録した、2026-08-12の「接続時ではなく構築時」の決定を覆すものであり、その理由もそこに記録する）。`Component::new()` は、論理的なインスタンスだけを作る。`mount(environment: EnvironmentContext)`（CI-3で導入し、CI-4で子孫の構築に必須になった）が、componentの有効な `EnvironmentContext` を確立する。これを `self.__mount_environment: OnceCell<EnvironmentContext>` に保存してから、`__build_view()` が、このcomponent自身の `#[environment(name)]` のフィールドを解決し、その後で、子孫の要素（入れ子の利用者componentのコンストラクタ引数を含む）を構築する。これは、`ThemeContext` の、visualのhostによる参照や、WPFの `ResourceDictionary`/`DynamicResource`、Flutterの `InheritedWidget` のような、Visual Treeへの接続に基づくものではない（`#[environment(name)]` のフィールドを解決する時点では、ElwindUIにまだVisual Treeがないため、いずれも当てはまらない。子孫の構築自体が、直後に、*同じ* `__build_view()` の呼び出しから行われる）。ただし、もうRustのcall stackに結び付いてもいない。

`#[environment(name)]` のフィールドは、`__build_view()` の中で、`self.__mount_environment.get().expect(..)` から解決し（`mount()` が必ず `__build_view()` の前に設定するため、この時点でないことはない）、各フィールドの割り当て済みの `Cell`/`RefCell` の格納領域を上書きする（structリテラルはフィールドを未設定にできず、実際の値はmountまで分からないため、`construct()` で `K::default_value()` を入れておく）。その後に設置する更新の購読も、同じ `self.__mount_environment` を読んで `.subscribe::<K>(..)` する。`__mount_environment` と別の、暗黙に取得した `__environment: EnvironmentContext` のフィールドは、もうない（CI-5が削除した）。viewを持つすべてのcomponentは、すでに無条件で `__mount_environment` を持つ（CI-3の、buildの冪等性の保護）。このため、それをEnvironmentの解決に再利用しても、componentごとの新しいフィールドは増えず、すでに存在するものの新しい*読み手*が増えるだけである。

`mount()` 自身の `environment` 引数は、明示的なcontextの下で構築される場合を除き、`application_environment()` が与える（`on_constructed()`/`new()` が直接呼ぶ）。`EnvironmentScope` の子、popupのcontent、templateのcontentは、mountせずに構築し、そのcontextに対してmountする。自然な親Componentのないイベントのcallbackの中のコードは、構築時のコードとまったく同じように `application_environment()` を呼ぶ。

DSLから見えるAPIで、`EnvironmentContext` を受け取る、または渡すものはない。componentの作者が書くのは、引き続き `#[environment(name)]`（`dsl_spec.md` §4。明示的に、コンストラクタ引数ではない）だけである。`#[environment(name)]` のフィールドは、引き続き、`#[prop]` に使うのと同じ、生成した型付きの、componentごとの通知の経路（`{Component}Property`、`docs/design/runtime/state_management_design.md`）で購読する。Environmentのために、汎用の実行時の `Binding` オブジェクトは導入しない。

### `EnvironmentScope`（実装済み。Issue #100を閉じた、Issue #80のCI-7）

`EnvironmentScope` は、codegen時の `view!` の構文であり、`UIElement` ではない。描画ノードを生成しない。その実装は、overrideしたcontextを派生し、各子を、（CI-6の既定である）`application_environment()` に対して自動でmountさせるのではなく、その派生したcontextに対して明示的にmountする。派生は、外側のscopeから `derive()` し（component自身の `self.__mount_environment`、または入れ子の `EnvironmentScope` では*外側の*scopeがすでに派生したローカル変数。このため、入れ子のscopeの連鎖が正しく合成される）、宣言したoverrideごとに `set()` する。

これを可能にするには、CI-3/CI-4/CI-6の仕組みに加えて、1つの追加が必要だった。CI-3以来最初の `elwindui-macros` の変更である（`crates/elwindui-macros/src/class.rs`）。viewを持つすべてのcomponentは、`new()` に加えて、無条件に生成する2つ目のコンストラクタ `__new_unmounted(..)`（`#[doc(hidden)] pub`）を得る。これは同一の構築を行うが、`new()` の生成本体が行う自動の `mount()` の呼び出しを*含まない*。`EnvironmentScope` の生成コードは、`Child::__new_unmounted(args)`、次に `child.mount(derived_environment.clone())` を明示的に呼ぶ。これは、*class*ごとのflagではなく、*呼び出し箇所*ごとの選択である。同じ再利用可能なcomponentの型が、viewのある場所では通常どおり構築され、別の場所では `EnvironmentScope` の内側で構築されることがある。このため、`#[class]` 単位の属性で制御する方式（検討して不採用とした）では機能しなかった。

`elwindui-codegen` の子elementのplanning（`plan_element`/`plan_children_in_scope`）は、修飾なしの `EnvironmentScope { .. }` の子を、リテラルの型名で検出する（`EnvironmentScope { key: value, .. }` は、まったく通常の `ElementNode` として解析される。`if`/`match`/`for` と違い、専用のDSL文法は不要だった）。そして、scope自身のoverrideの属性を持つ、軽量なmarkerの `PlannedNode` として計画する（`ENVIRONMENT_SCOPE_MARKER`。`DYNAMIC_CHILD_SLOT_MARKER` の「本物の解決済みの型には決してならない」という規約を踏襲する）。このmarkerは、子の*前*に置く。このplanningが、平坦なモデルの通常の後順（子が親より先）の規約を意図的に破る、唯一の箇所である。scope自身の `let #binding = <outer>.derive(); ...;` の文は、それを名指しする子の構築の文より前に存在しなければならないためである。scope自身の子には、それぞれ、そのローカル変数の名前を付ける（`PlannedNode::environment_scope: Option<syn::Ident>`）。`emit_construction` の `has_view` の分岐がそれを使い、通常の `Type::new(args)` の経路と、`Type::__new_unmounted(args); binding.mount(scope_var.clone());` の経路を選ぶ。

`EnvironmentScope` の直下の `if`/`match`/`for` は、後のrefreshが作る要素を含めて、その要素を、scopeが保持するcontextに対してmountする。分岐の内側に書いたscopeは、その分岐に属する。`component_lifecycle_design.md` §4fと§4kを参照。

### 変更の伝播

`EnvironmentContext::set` による値の設定は、その特定のキーのcellへの生存中の購読を持つcomponentだけに通知する。祖先を共有するcontextの下のすべてのcomponentではない。これは、context全体で1つのrevision counterより、意図的に粒度を細かくしている（「検討した代替案」を参照）。

**有効値の購読と `clear`（Issue #138）。** 購読は、最初に解決したcellだけではなく、そのcontextでのキーの*有効な*値に従う。

- `EnvironmentContext::subscribe::<K>` は、現在解決されているcellに、**guard**を通じてlistenerを登録する。また、自身のcontextとすべてのancestorに、`K` の**再解決のhook**を1つずつ登録する（`EnvironmentState::topology`）。
- contextの最初の `set::<K>`（自身の新しいcell）と `clear::<K>`（自身のcellの削除）は、そのcontextの `K` のhookを実行する。各hookは、自身の購読のcontextを再解決する。有効なcellが変わっていれば、まず新しい登録（新しいcell、新しいguard、新しいgeneration）を確定し、古いguardを切り離し、その後1回通知する。
  - 子孫の購読には、すべてのancestorに登録しているため届く。
  - 兄弟は影響を受けない。`K` を自身でoverrideする子孫も同じである（有効なcellが変わらない）。
- 各登録は自身のgenerationを持ち、そのguardが配送するのは、購読が活性であり、**かつ**そのgenerationが現在の登録のものである間だけである。判断するのは、cellのidentityではなく登録のidentityである。置き換えられた登録のguardを保持する通知のsnapshotは、購読がその後同じcellに戻っていても（1回の通知の中でのA→B→A）、何もしない。取り消しの前に取ったsnapshotも同じである。新しい登録の確定は、古い登録を解放する前に、古いguardを無効にする。取り消しは、何かを切り離す前に、活性のflagを消す。
- すでに `K` を所有するcontextへの `set` は、引き続きそのcellをその場で変更する。これが通常の経路である。

### backendとの関係

Environmentの解決は、完全に `elwindui-core`/`elwindui-codegen` の関心事である。backendの状態を読み書きせず、Visual Treeの中のbackendのhelper・hostのノードにも依存しない（`theme_environment_spec.md` §2）。backendが観察するのは、通常の `#[prop]` の値をすでに観察しているのと同じように、componentが読む解決済みの値だけであり、`EnvironmentContext` 自体を観察することはない。

### 所有と生存期間

`EnvironmentContext` とそのcellは、`Rc` で所有し、共有する。`EnvironmentScope` のoverride（またはrootの既定値）が実際に作るcell以外に、`Control` ごとの割り当ては起きない。`#[environment(..)]` のフィールドを宣言しないcomponentは、何も購読せず、cloneしたcontextのhandleを保持する以外のコストを払わない。

購読（Issue #138）は、自身の登録（現在のcell、guard、generation）とhookを所有する。contextは、`topology` の一覧でだけhookを保持し、cellはguardだけを保持し、hookとguardは、購読とcontextをweakに参照する。`Subscription` を破棄すると、それを不活性にし、次に、連鎖上のすべてのcontextからhookを、現在のcellからguardを取り除く。借用中の一覧（通知の進行中）は、guardがすでに不活性であるため、安全に飛ばせる。

コスト: 購読は、O(深さ) のhookの登録である。topologyの変更（最初のoverrideまたはclear）は、その1つのcontextに、そのキーについて登録されたhookを実行し、それぞれがO(深さ) の解決である。その場での値の変更のコストは、以前とまったく同じである。

### 代替案: contextごとの有効slotの中継（置き換え済み、未実装）

Issue #138で最初に承認された設計は、contextごと、キーごとの**有効slot**を記述していた。slotが、context自身のcellまたは親のslotを中継し、子孫のslotが親のslotへ連鎖し、購読者は自身のcontextのslotに接続する。実装は、代わりに、前述の購読ごとのhookを使う。2つの違いは次のとおり。

- **所有:** 中継は、contextが所有する共有オブジェクトになり、（context、キー）ごとに遅延して作り、購読者と子のslotが生かし続ける。hookは各購読が所有し、contextは、取り除ける参照だけを保持する。
- **計算量:** 中継の連鎖は、（context、キー）ごとに1回O(深さ) であり、追加の購読者ごとにO(1) である。hookは、購読者ごとにO(深さ) である。topologyの変更は、どちらのモデルでも、影響を受ける中継またはhookの数に比例する。
- **古い配送:** どちらのモデルも、中継またはlistenerに、同じ、生存と現在の登録（generation）のguardを必要とする。古い通知を排除するのは、topologyの構造ではなくguardである。

リポジトリの所有者は、2026-11-29に、中継の設計に代えてhookのモデルを承認した（Issue #138）。contextに長く生存する新しいオブジェクトを追加せず、解放を完全に購読だけで行えるために選んだ。深い連鎖での購読者の数が、測定で確認されたコストになった場合は、公開APIも配送の意味も変えずに、中継のモデルでhookを置き換えられる。

### テストの方針

伝播とinvalidationの対象範囲（Issue #84の受け入れ条件）:

- 変更していないキーは、親と子のcontextで同じcell（`Rc` のidentity）に解決される。
- `EnvironmentScope` のoverrideは、overrideしたキーにだけ新しいcellを割り当て、兄弟のキーは親のcellのidentityを保つ。
- cellの値の変更は、そのキーを読むcomponentだけをresyncし、同じcontextを共有する無関係な兄弟はresyncしない。
- 入れ子の子componentの構築を通じた `EnvironmentContext` の受け渡しは、Visual Treeへの接続の順序に依存せず正しい。
- `#[environment(...)]` と `#[param]`/`#[prop]`/`#[state]`/`#[bindable]` の組み合わせ、および解決できない `#[environment(name)]`/`EnvironmentScope` のキーは、実行時ではなくmacro展開時に拒否される（`dsl_spec.md` §13 規則33–35）。

### 検討した代替案

**2026-08-12の「接続時ではなく構築時」の決定は、2026-08-13に覆した（Issue #80のCI-5）。** この文書は以前、Environmentの解決は構築時のままでなければならないことを、確認済みの設計reviewの結果として記録していた。ElwindUIの `view!` は、接続する先の `UIElement`・Visual Treeが存在する前に、componentの子孫の木を同期的に構築するためである。また、すべての子の構築の呼び出しに渡していく*明示的な隠しコンストラクタ引数*は、すでに試して不採用とし（Issue #84/PR #101）、threadローカルの暗黙のstackを選んでいた。コンストラクタへの受け渡しは、componentがEnvironmentを使うかどうかにかかわらず、workspaceのすべての生成コンストラクタのシグネチャに影響するためである。

リポジトリの所有者は、Issue #80の、Componentの構築・mount・buildのlifecycleのrefactoringの一部として、その決定を覆すことを明示的に承認した（その取り組みの追跡文書である `component_lifecycle_design.md` を参照）。解決は、現在は**mount時**である。componentの `#[environment(name)]` のフィールドは、`construct()` の内側で行う、独立した2つ目の暗黙の読み取りからではなく、自身の `mount(environment)` の呼び出しが受け取った `EnvironmentContext` から解決する（前述の§「解決とcomponentとの統合」）。

**これが、2026年の、コンストラクタ引数の受け渡しの誤りを繰り返さない理由**: `mount(environment: EnvironmentContext)` は、Environmentの*ために*追加した引数ではない。viewを持つすべてのcomponentがすでに持つlifecycleの基本操作（Issue #80のCI-3）であり、componentがEnvironmentを使うかどうかとは独立に、論理的な構築（`new()`）と最初のviewのbuildを分けるために導入した。このため、`__build_view()` の内側で `self.__mount_environment` を読んでも、`#[environment(..)]` のフィールドを宣言しないcomponentに、新しい引数も、新しいstructのフィールドも、新しい生成コードも増えない。`__mount_environment: OnceCell<EnvironmentContext>` は、すでに無条件に存在する（CI-3自身の、buildの冪等性の保護である）。Environmentを使うcomponentの `#[environment(name)]` のフィールドは、無関係な理由ですでに存在するフィールドの、もう1つの*読み手*にすぎない。これが、不採用とした2026年の方式との構造的な違いである。そちらでは、呼び出し先が必要とするかどうかにかかわらず、入れ子のすべての `Type::new(args)` の呼び出し箇所に新しい引数が増えた。こちらでは、Environmentを使うcomponent*自身*のフィールド解決のコードが、いずれにせよ計算して `self` に保存される値を読む。

以下の残りの理由は、この変更の影響を受けず、引き続き有効である。

- **`EnvironmentContext` ごとに1つの単調なrevision counter**（`ThemeContext` を踏襲する）: 不採用。contextの下の、Environmentを使うすべてのcomponentが、自身の読む特定のキーだけではなく、そのcontextのどこのoverrideに対しても、再確認を強いられる。これは、仕様の「必要なControlだけStyle参照」のメモリ方針に反し、Environmentのinvalidationを、それが補完するはずの、より狭いThemeのtokenの範囲より粗いものにする。
- **文字列をキーとする動的な参照**: 仕様が明示的に禁止しているため、また、解決を静的に型付けし、実行時の失敗に先送りせず、macro展開時に `elwindui-codegen` が検査できるように保つため、不採用。
- **Environmentを、Visual Treeへの接続だけで解決する**（`ThemeContext` の、visualのhostによる参照、WPFの `ResourceDictionary`/`DynamicResource`、Flutterの `InheritedWidget`）: この変更の後も、ElwindUIが行うことではない。`#[environment(name)]` のフィールドを解決する時点で、接続する先のVisual Treeのノードは、やはり存在しない（mount時は、同じ `__build_view()` の呼び出しの中で子孫の構築に先行する。それらのシステムの接続時の解決のように、完成したVisual Treeの後に来るのではない）。mount時は、この節が元々検討した2つの選択肢（構築時と接続時）が考慮していなかった中間である。Rustのcall stackに結び付いておらず（暗黙の構築時の方式と違う）、完成したVisual Treeにも結び付いていない（真の接続時の方式と違う）。
- **すべての子の構築の呼び出しに渡していく、明示的な隠しコンストラクタ引数**（`elwindui-codegen` の `build_component_args`/`emit_construction`）: 以前と同じ理由（Issue #84/PR #101）で、引き続き不採用。`mount(environment)` はこれでは*ない*。`mount()` がこの特定の失敗を避けられ、単なるコンストラクタ引数では避けられない理由は、前述の、決定を覆した理由を参照。
- **SwiftUIの `@Environment` を、選んだ仕組みの文字どおりのモデルとする**: この文書の以前の版は、（現在は取り除いた）threadローカルのstackを、「SwiftUIの `@Environment` と同じように」動くと説明していた。この比較は、すでに一度訂正した（SwiftUIは、call stackの入れ子ではなく、永続し差分を取り直す属性graphの中の、木の位置で解決する。Flutterの `InheritedWidget`/`BuildContext` に近い。暗黙の仕組みにより近い類例は、Composeの `CompositionLocal` だった）。暗黙のthreadローカルの伝播自体がmount時の伝播に置き換わったため、ElwindUIの仕組みは、木の位置に基づく系統（SwiftUI/Flutter）へさらに*近づいた*。`mount(environment)` は、Rustのcall stackではなく、CI-4で確立した明示的なmount・木の関係に沿って伝播する。ただし、差分を取り直す永続的なgraphではなく、親から明示的な引数で渡すモデルのままである。
