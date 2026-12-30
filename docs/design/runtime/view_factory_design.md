# ViewFactory: 汎用の遅延View factory

規範となる仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)（`context_popup`）

追跡Issue: [#161](https://github.com/puchinya/elwindui/issues/161)（本書自身の範囲である `ViewFactory` のruntime・backendの基盤）。宣言的な `context_popup: view! { .. }` のDSL codegenの糖衣構文（§3）は [#162](https://github.com/puchinya/elwindui/issues/162) に分割し、実装済みである。変換の仕組みの全体は、`docs/design/runtime/popup_context_menu_design.md` の「Declarative `context_popup: view! { .. }` DSL」の節を参照。以下の§3・§4は、本書のより狭い観点からの短い要約として残す。

## 1. `ControlTemplate<C>` との関係

`ViewFactory` と `ControlTemplate<C>`（`docs/design/runtime/control_template_design.md`）は、**別々の公開型**である。一方が他方の別名でも、共通の公開上位型を持つものでもない。これは意図的であり、後で統合すべき見落としではない。

`ControlTemplate<C>` は、`ViewFactory` が共有しない、Control固有の意味を持つ。宣言したtemplateの親の別名（強く型付けされた `Weak<C>`）、`ContentPresenter`・論理contentとtemplateのvisualの分離、所有するControlのmountの寿命全体で固定されるtemplateの選択（`mount()` で1回選び、再評価しない）である。`ViewFactory` はこのどれも持たない。lifecycleが1つの所有者のmountの寿命から独立しており、新しい要求のたびに再び構築されうるcontentのためのものである（2回目に開いたpopupは、同じtemplate instanceの再選択ではなく、無関係な2回目の `ViewFactory::build` の呼び出しを得る）。

2つの型が共有するのは、非公開の格納領域の形だけである。

```rust
struct DeferredViewFactory<C> {
    factory: Rc<dyn Fn(C) -> Option<Rc<dyn UIElementExt>>>,
}
```

（`crates/elwindui-core/src/ui/view_factory.rs`、`pub(crate)`、exportしない）。`ControlTemplate<C>` は `DeferredViewFactory<ControlTemplateContext<C>>` を包み、`__build` で `Option` を外す（自身のcontractが、factoryが常にrootを作ることを保証する。構築の間 `ControlTemplateContext<C>::control: Rc<C>` は常に生存しているので、呼び出し側から見て構築は失敗しない）。`ViewFactory` は `DeferredViewFactory<ViewBuildContext>` を包み、端から端まで `Option` を返す。`ViewBuildContext::owner: Weak<dyn UIElementExt>` は、構築時にはすでに破棄されていることがあるためである。

## 2. `ViewFactory` / `ViewBuildContext`

```rust
pub struct ViewBuildContext {
    pub owner: Weak<dyn UIElementExt>,
    pub environment: EnvironmentContext,
}

pub struct ViewFactory {
    factory: DeferredViewFactory<ViewBuildContext>,
}

impl ViewFactory {
    pub fn new(factory: impl Fn(ViewBuildContext) -> Option<Rc<dyn UIElementExt>> + 'static) -> Self;
    pub fn build(&self, context: ViewBuildContext) -> Option<Rc<dyn UIElementExt>>;
    pub fn build_for_any_owner(
        &self,
        owner: &Weak<dyn std::any::Any>,
        environment: EnvironmentContext,
    ) -> Option<Rc<dyn UIElementExt>>;
}
```

`ViewBuildContext` は、popup固有のフィールド（閉じるためのhandle）を持たない。popup固有の値（`PopupDismissAction`）は、`ViewBuildContext` 自体ではなく、popupのscopeを持つ `EnvironmentContext` を通じて渡す（`docs/design/runtime/popup_context_menu_design.md` §6）。これにより `ViewFactory` は、本当に汎用のprimitiveに留まる。現在の利用者は、`context_popup`（`crate::ui::element::UIElement::context_popup`）と `TrayIcon::popup`（`crate::ui::controls::tray_icon::TrayIcon`。`UIElement` ではないため `build_for_any_owner` を使い、`ViewBuildContext::owner` の既存の `Weak<dyn UIElementExt>` のシグネチャを壊さずに、所有者の生存の確認を保つ）である。将来は、遅延するtabのcontent、dialog、sheet、popoverが使う可能性がある。

`owner` は常に `Weak` である。`ViewFactory` の値は、通常、その遅延viewの*対象*である要素自身のプロパティとして保存される（例えば、popupを開く要素の `context_popup`）。このため、所有者を強参照でcaptureしたfactoryは、そのプロパティを通じて所有の循環を作る。`build` が、破棄済みの `owner` を解決できずに `None` を返すこと（panicしたり、何らかの既定に切り替えたりしないこと）は、「templateの取得から構築までの間に所有者がなくなった」場合の、文書化・テスト済みのcontractである。

## 3. 宣言的な `context_popup: view! { .. }`（Issue #162で実装済み）

`context_popup: view! { .. }`（通常のComponent本体と同じ `view!` 文法を、popupを開く時点まで遅延したもの。別のDSLではなく、`view!` の既存のparser・AST・codegenの構築経路を再利用する）をコンパイルする恒久的なarchitectureは実装済みであり、Issue [#162](https://github.com/puchinya/elwindui/issues/162) で追跡する。

元の調査（#162に記録）が示した設計上の問いは明確である。`context_popup: view! { .. }` の中に書かれた修飾なしの識別子（例えば `item: selected_item` は、*外側*のComponent自身のフィールドを参照する）は、templateの親の、宣言した別名の規約ではなく、通常の `view!` 本体の中の裸の名前とまったく同じように、つまり通常の入れ子の要素がすでに使う `self`/`vm` のアクセサ書き換えの仕組みを通じて解決しなければならない。採用した解決策は、`view! { .. }` のblock全体を、macro展開時に、自身の隠れた `ComponentDef`/`ViewDef` へ変換する。これは本物の通常のComponentであり、唯一の合成フィールド（`__view_owner: Weak<Owner>`）を、weakな所有者とEnvironmentの伝播について、templateのweakな親とまったく同じように扱う。変換した本体は本当に通常のComponentなので、`codegen.rs` にある、*DSLの属性値*の裸の名前を解決する既存の経路（`emit_expr` 自身の `ViewExpr::Path` の処理。*構造的な* `view!` の構文としての `on_mount`/`lets`/`if`/`match`/`for`、要素・値のcodegen）は、新しい `ViewExpr`/`ClosureBody` の分岐なしに、すでに本体の内部を正しく扱う。その処理が適用する暗黙の所有者へのfallbackは、schemaで条件付ける（PR #165。`ImplicitOwnerDef::readable_fields`。元のComponent自身の有効なフィールドから1回計算する）。元のComponentの、実際に読み取り可能なフィールドである裸の名前だけが、`__view_owner.<name>()` に切り替わる。元のComponentと関係のない通常のRustの名前を書き換えることはない。

これは、`on_mount { .. }`/`on_unmount { .. }`/`on_update { .. }` のblockと、`on_*` イベントhandlerのclosure本体の中の*生のRust*には**及ばない**。それらはDSLの文法ではなく、任意の制約のないRustの文の並びであり、イベントhandlerのためにすでに存在した別の `syn::visit_mut::VisitMut` のパス（`ViewClosureRewriter`/`rewrite_view_closure_block`/`rewrite_view_closure_expr`）が走査する。このパスには一般化が必要だった。暗黙の所有者へのfallback（`ViewClosureRewriter::resolved_implicit_owner_field`。`resolved_owner` がすでに使う、2要素の `owner.field` の仕組みを再利用する）を加えた。これにより、これらの生のblockの中の裸の名前が、元のComponentの読み取り可能なフィールドだと分かっている場合（上のDSL属性値の経路が参照するのとまったく同じ `ImplicitOwnerDef::readable_fields` のschemaなので、両方の経路の判断が一致する）、DSLの属性値の裸の名前と同じように `__view_owner` へ切り替わる。schemaに*ない*、隠されていない裸の名前（moduleの定数、`None`、自由関数の呼び出しなど、元のComponentと無関係なもの）は、通常のRustのまま残し、書き換えない。元のComponentのフィールドかどうかを確認せずに、隠されていない*すべての*裸の名前を所有者へ切り替えると、そのような名前が、見せかけの `__view_owner` のgetter呼び出しへ誤ってコンパイルされるためである。*書き込み可能*だと分かっている元のComponentのフィールド（`Prop`/`State` だけ。`ImplicitOwnerDef::writable_fields`）である裸の名前への代入も、その所有者の生成済み `set_<name>` setterを通す（`resolved_implicit_owner_setter`）。このため、popupのイベントclosureの中の `selected = true;` は、何も起こさないのではなく、外側のComponent自身の状態を実際に変更する。生のRustは（`view!` 自身の属性値の文法と違って）任意の入れ子のscopeを含みうるため、実際の字句scopeのstackが、`let`/`if let`/`while let`/`match`/`for`/入れ子のclosureの束縛を追跡する。blockごとに1つの平坦な集合では、外側のフィールドの読み取りと同名のローカルによる隠蔽を組み合わせたblockの意味が変わってしまう。ローカルの束縛は、読み取りと書き込みの両方で、実際のRustのscopeが有効とみなす範囲だけ、暗黙の所有者を隠す。これは、元の設計が意図した意味で、引き続き「popup用の第2のバインディングの仕組みを持たない」ものである。`context_popup` 専用の並行した仕組みに置き換えたのではなく、すべての `on_click` handlerがすでに通っていた*同じ*書き換え処理を一般化した。

同じschemaは、上の1要素のfallbackだけでなく、*元のComponentで修飾した*2要素のpath（`vm.label`、`vm.save`）と、直接の裸のフィールドの反応性も扱う。`ImplicitOwnerDef::bindable_fields` により、`emit_path_get`/`emit_setter`/`ViewClosureRewriter` は、`#[bindable]` の所有者を、存在しない `self.vm` ではなく `__view_owner` を通じて橋渡しする。`ImplicitOwnerDef::reactive_fields` により、依存の走査（`collect_view_expr_owner_properties`/`view_expr_has_reactive_dependency`/`view_expr_depends_on`）は、直接の裸のフィールドを、隠れたComponentの既存の `__view_owner` 購読の実際の依存として認識する。これがなければ、そのようなフィールドは、popupを開く時点では正しく読めても、popupが開いている間に更新されない。このように参照した `#[bindable]` の所有者も、自身の実際の `ObservableExt` の購読を得る（隠れたComponentには直接購読できる物理的なフィールドがないため、`__view_owner` を通じて橋渡しする）。物理的なbindの所有者がすでに持つものとまったく同じ形の再同期methodを再利用する。導出と出力の詳細は `docs/design/tools/codegen_design.md` §3.35 を参照。

本当に新しいのは、`context_popup` の位置にある `view! { .. }` のtoken列を認識し、隠れた組に取り出し、popupを開くたびに新しいinstanceを構築する `ViewFactory::new(..)` のfactoryを出力するための、小さな範囲だけである。3つの部分（変換、weakな所有者のcodegen、factoryの出力）からなる仕組みの全体は、`docs/design/runtime/popup_context_menu_design.md` の「Declarative `context_popup: view! { .. }` DSL」の節を、変換のパスと、生のblockの書き換え処理が持つ字句scopeのstackの仕組みは、`docs/design/tools/codegen_design.md` §3.35 を参照。

完全に手動で制御したい場合は、引き続き、低水準の `ViewFactory::new(|ctx| ...)` APIで `context_popup` を直接書ける（例は `crates/elwindui/tests/context_menu_and_popup.rs`）。上の宣言的な糖衣構文は、まさにそのAPIへコンパイルされる。

## 4. 2つの異なるcontract（混同しない）

本書自身の範囲（§1〜§2）と#162の範囲（§3）は、どちらも実現済みだが、保証する内容が違う。この違いは、暗黙のままにせず明示するだけの重要性がある。

**`ViewFactory` のruntimeのcontract（本書で実現）**が保証するのは、次だけである。

- factoryのclosureは、宣言時ではなく、遅延した構築・表示の時点で呼び出される。
- `ViewBuildContext::owner` は `Weak<dyn UIElementExt>` として与えられる。
- `derive()` した、popupのscopeを持つ `EnvironmentContext` が与えられる。
- 構築時に所有者がすでにないことがあり、その場合 `build` は `None` を返す。これは、`ctx.owner` を確認しないfactoryが迂回できる文書上の意図ではなく、`ViewFactory::build` 自体が機械的に強制する（factoryを実行する前の `context.owner.upgrade()?`）。

手書きの `ViewFactory::new(|ctx| ...)` のclosureが、所有者の*現在*のフィールド・状態の値を自動的に読むことは**保証しない**。`ViewFactory::new` は任意のRustのコードを受け取る。呼び出し側は、`ctx.owner` を通じて正しく読むことも、誤って古い値をcaptureすること（例えば `move |_ctx| { /* uses `selected_item` captured by value before this closure was even stored */ }`）も、同じように簡単にできる。runtimeの型は、見えない書き方の規律を強制できない。

**宣言的な `context_popup: view! { .. }` のDSLのcontract（§3、#162）**は、さらに次を保証する。

- *外側*のComponent自身のフィールド・状態を参照する裸の識別子は、それより前の時点の記録ではなく、popupを開く時点で新しく読む。
- 外側のComponentに対する生成したcaptureは `Weak` であり、本書の、強い循環を作らないという規則に一致する。
- 生成したpopupのcontentが作るバインディング・購読は、外側のComponentではなく、そのpopup instance自身の寿命に属する。

`docs/specs/ui_spec.md` の「ownerの現在値を評価する」という表現は、2番目の（宣言的な）contractの挙動を述べたものである。1番目の（低水準の `ViewFactory` の）contractが機械的に強制する保証ではない。1番目のcontractで述べたとおり、手書きのclosureは、誤って古い値をcaptureしうるためである。

## 5. `popup_dismiss`: フレームワーク組み込みのEnvironment Key

`PopupDismissAction`/`PopupDismissActionKey`（`crates/elwindui-core/src/ui/popup/mod.rs`）は、通常の `#[environment(name)]` のDSLフィールド構文で、固定の名前 `popup_dismiss` により解決できる。`component_frontend::lookup_builtin_popup_dismiss_key` を使う。これは、Semantic StyleのBrushのKey（`primary`/`secondary`/.../`link`、`theme_environment_spec.md` §7）がすでに使う「フレームワークが所有する組み込みKeyで、`#[elwindui::environment_key]` の宣言が不要」な解決経路と同じであり、`Value` の型が（`BrushStyle` でない）別の型であるだけである。

```rust
#[environment(popup_dismiss)]
dismiss: Option<elwindui::core::ui::popup::PopupDismissAction>,
```

フレームワークのKeyの既定値は `None` である（`PopupDismissActionKey::default_value()`）。`ContextMenuService::open_custom_popup` は、派生した、popupのscopeを持つEnvironmentに `Some(..)` を設定する（`docs/design/runtime/popup_context_menu_design.md` §6）。フレームワークのDSL管理の経路は、popupのscopeの外に有効な閉じる操作を設定しない。低水準の型付きRust（`EnvironmentContext::set::<PopupDismissActionKey>(..)`）は、`theme_environment_spec.md` §2 に従い、引き続き公開Keyを明示的に上書きできる。これは「popupの外では常に `None`」という絶対的なruntimeの保証ではなく、DSL管理のpopupの仕組み自体が行うことを述べたものである。この機能は#162とは独立に動作する。低水準の `ViewFactory` API（§4の1番目のcontract）を通じて、Componentがそれを端から端まで使う例は、`crates/elwindui/tests/context_menu_and_popup.rs` の `popup_dismiss_environment_field_*` テストを参照。

## 6. `elwindui-core`・backend層の規則

popupの経路は、上のDSLの問題とは独立に、次の規則の上に作る。

- `ViewFactory::build` 自体が、所有者の生存を強制する（factoryを呼び出す前の `context.owner.upgrade()?`）。このため、破棄済みの所有者に対してfactoryが呼ばれることはない。
- `ContextMenuService::open_custom_popup` は、所有者の要素を受け取り、popupのscopeを持つ `EnvironmentContext` を派生し、`PopupDismissAction` を設定し（§5のとおり宣言的にも解決できる）、`Option<Rc<dyn PopupSurfaceHandle>>` を返す。factoryが構築を断った場合、popupの表示前に閉じる要求が届いた場合、backendが表示できない場合は `None` である。
- `PopupDismissAction` は、非公開の `PopupDismissState`（`Building` / `Open(Weak<..>)` / `Dismissed`）を持つ。`Building` の間の閉じる要求（content自身の `on_mount` からのものを含む）は、表示を中止し、contentをunmountする。`Building` からの遷移は、1回の可変借用で行う。`Building` → `Open`、または `Dismissed` は `Dismissed` のままで、作ったばかりのhandleを公開せずに閉じる。backendのnativeの「表示」が同期的に配送することがあるためである。
- `PopupHost::show_popup` は失敗しうる。失敗すると、Coreは構築済みのcontentをunmountして `None` を返し、mountされたのに一度も表示されない部分木を残さない。backendは、中身のないhandleを返してはならない。
- 両方のbackendのpopupを閉じる経路は、`unmount_subtree` を呼ぶ。移植可能な、backend共通の保証は、閉じるすべての経路で、ElwindUIのhostの木の切り離し（`TreeHost::clear_tree()`）より前にunmountすることである。各backendの*フレームワークが始めた*closeは、さらに、自身が発行するnativeの表示・切り離しの呼び出し（AppKitの `removeChildWindow`/`orderOut`、WinUI3の `SetIsOpen(false)`）より前にunmountする。WinUI3には例外が1つある。nativeの `Popup.Closed` イベントは、WinUIが `Popup.IsOpen` を変えた*後*にだけ発生する。このため、（`close()` とは別の）`on_native_closed` が提供するのは、移植可能な順序だけである。分岐ごとの順序は [`popup_context_menu_design.md`](popup_context_menu_design.md) §6・§7 を参照。
- 両方のbackendの `InnerPopupSurface` は、contentのrootを `RefCell<Option<Rc<dyn UIElementExt>>>` として持ち、`close()` が完了すると取り出す。このため、閉じられたが到達可能な `PopupSurfaceHandle` が、unmount済みの部分木を生かし続けることはない。
- WinUI3の `InnerPopupSurface::show` は、失敗しうるnativeの準備（座標変換、`Popup::new()`、プロパティのsetter、`Closed` の登録、`SetIsOpen(true)`）がすべて成功した後にだけ `request.content` を接続し（`TreeHost::set_tree`）、失敗はすべて `None` として報告する。`SetIsOpen(true)` の後と、contentの接続の後に `is_open` を確認し、表示・接続の途中に割り込む同期的なnativeの `Closed` イベントを検出する。
- `component_frontend::lookup_environment_key`（読み取り）と `lookup_writable_environment_key`（`EnvironmentScope`/`#[elwindui::theme]`）は別である。このため `popup_dismiss` は、`#[environment(popup_dismiss)]` で読めるが、どちらのDSLの書き込み経路でも書き込めない。Semantic StyleのBrushのKeyは両方で解決する。同じcrateの利用者が `popup_dismiss` という名前のKeyを宣言すると、組み込みを隠し、書き込み可能になる。規範となるcontractは、`docs/specs/dsl_spec.md` §4・§13（規則34〜36）と `docs/specs/theme_environment_spec.md` §2 である。

回帰テスト: `elwindui-core` のpopupの単体テストと `crates/elwindui/tests/context_menu_and_popup.rs`。
