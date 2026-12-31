# ControlTemplate 仕様

追跡Issue: [#187](https://github.com/puchinya/elwindui/issues/187)

## 1. 範囲

`ControlTemplate<C>` は、`Control` を継承する型のvisual部分木を作る、型付きの遅延factoryである。`NativeControl` は、backendがnativeのvisual構造を所有するため対象外とする。mountは有効なEnvironmentを確立し、型付きのtemplate providerを設定するが、選択と構築は、mount後に最初にtemplateの適用が成功したときに行う。適用が成功した後にEnvironmentの値が変わっても、mount済みのcontrolのtemplateを付け直すことはない。

## 2. 型付きの宣言

```rust
let template: ControlTemplate<MyButton> = template_view!(|button: MyButton| {
    Grid {
        TextBlock { text: button.label }
    }
});
```

`template_view!` は、`ControlTemplate<T>` を返す式を作るmacroである。本体で使う親の別名と、正確な対象型 `T` は、どちらもheaderが唯一の正本である。期待される結果の型から対象を推論することはない。別名は、対応するコンパイル時の能力がある場合、通常の型付きgetter・イベントの接続を使う。再利用するtemplateは、適切な `ControlTemplate<T>` を返す通常のRust関数であり、同じ単独の形を使う。componentの既定template、単独のtemplate、通常の `view!` の本体は、要素、プロパティ、content、イベント、lifecycleブロック、動的領域、Environmentの伝播について、同じ文法と意味を持つ。共通の変換方式は [`control_template_design.md`](../design/runtime/control_template_design.md) で述べる。

### 2.1 読み取りと書き込みの能力

templateの親プロパティへのアクセスは、2つのコンパイル時の能力に分かれる。

- `TemplateProperty<KEY>` は、値をcloneするgetterと変更の購読を提供する。
- `WritableTemplateProperty<KEY>` は、それに型付きのsetterを加える。

書き込みの能力は、実際のsetterを持つ有効な `#[prop]` と `#[state]` のフィールドにだけ存在する。computed、environment、読み取り専用、派生など、設定できないフィールドは読み取れるが、`WritableTemplateProperty<KEY>` を提供しない。したがって、templateの `<=>` bindingや `button.set_<field>(...)` は、Rustのtrait解決で失敗する。実行時のpanicや、何も起きない代入になることはない。継承した書き込み可能なフィールドは、宣言した祖先自身の値を書き込む。

`on_update(field, ...)` の選択リストは、`label` や `source` のような修飾なしのフィールド名のリストである。`on_update(button.label, ...)` のような親の別名を使うパスは、選択の形ではない。別名で修飾したパスは、template本体の中での読み取り、setter、bindingに使う。

`KEY` は、フィールド名から導くコンパイル時のtokenである。1つの型の2つのフィールド名が同じtokenになった場合は、コンパイルが失敗する。衝突が黙って解決されることはない。

### 2.2 対象の能力の境界

`ControlTemplate<C>` は、`C: ControlExt + 'static` を満たす、`NativeControl` でない任意の対象を受け付ける。このため、プロパティを使わない `template_view!` は、`Control` や `ContentControl` のような、フレームワークまたはclassが管理する生の対象でも使える。

templateの親プロパティの型付きパスは、能力で制限される。

- `<alias>.<property>` には `TemplateProperty<KEY>` が必要である。
- `<alias>.set_<property>(...)` と双方向bindingには `WritableTemplateProperty<KEY>` が必要である。

Controlから派生した生成 `#[component]` の型は、有効なプロパティからこれらの能力を公開する。対象自身のフィールドと、生成componentの祖先が宣言したすべてのプロパティを含む。対象が自身のviewや型付きtemplateを宣言する場合も、通常のviewを継承する場合も同じである。WinUIと同じく、派生controlは、再宣言や参照をしなくても、継承したプロパティをtemplateに公開する。自身のpresentationを宣言せず、生成Controlから派生した生成componentは、baseが通常のviewを宣言していても型付きtemplateを宣言していても、それ自体がControl（baseの上の合成）であり、同じ自身のプロパティと継承したプロパティを公開する。継承したプロパティの読み取り、書き込み、購読は、宣言した祖先の値に作用する。購読は、自身のプロパティについてだけ発火する。フレームワークまたはclassが管理する生のclassが宣言したプロパティ（例: `Control` や `UIElement` のプロパティ）には、プロパティごとの変更通知がない。このため、対象自身のviewが参照する場合にだけ橋渡しする。「Controlから派生した」とは、対象のclassの連鎖が、明示的な `#[class(capabilities(template_properties))]` の宣言（[`macro_class_spec.md`](macro_class_spec.md) §3）を持つことを意味する。フレームワークの `Control` がこれを宣言しているため、`Control` を継承するすべてのclassが持つ。この連鎖の外のclassは、名前が何であっても自動の橋渡しを受けない。宣言を継承するclassは、橋渡しを1回だけ受ける。明示的な `template_view!` の対象は、これに関わらず橋渡しを保つ。フレームワークまたはclassが管理する生の `ControlExt` の型が、templateプロパティの橋渡しを公開することは、このcontractでは要求しない。その能力がないプロパティを使うと、コンパイルエラーになる。

`#[component]` の宣言の中では、予約された擬似フィールド `template: template_view!(|alias: Self| { ... })` が、component型の既定の `ControlTemplate<Self>` を宣言する。componentの既定templateは、対象に `Self` を使わなければならない。別名は作者が明示的に選ぶ。これは `#[prop]`、instanceのフィールド、監視可能なプロパティ、実行時のsetterのいずれでもない。

```rust
#[elwindui::component(inherits ContentControl)]
struct CustomButton {
    #[prop(default = String::new())]
    label: String,

    template: template_view!(|button: Self| {
        Border {
            TextBlock { text: button.label }
        }
    }),
}
```

`template_view!` の本体（componentの既定でも単独でも）は、visual treeだけを持つ。root要素より前のトップレベルの設定（`key: value`、`<=>` binding、`on_*` handler、attached property、`#[shortcut]`）は、コンパイルエラーになる。root要素のための設定は、その要素の中に書く。Control自身のための設定は、componentの `body: view! { .. }` のトップレベルに、`template:` と並べて書く。そこでは、トップレベルの設定はもともとcomponent自身を意味する（WinUIでも、Control自身の挙動はControl側に宣言し、templateの中には書かない）。

```rust
#[elwindui::component(inherits ContentControl)]
struct CustomCheckBox {
    #[prop(default = false)]
    is_checked: bool,

    body: view! {
        tab_stop: true
        on_tapped: |e| { is_checked = !is_checked }
    },

    template: template_view!(|check_box: Self| {
        HorizontalLayout { TextBlock { text: "check" } }
    }),
}
```

`template:` と並ぶ `body:` には、トップレベルの設定だけを、通常の構文と意味で書ける。要素、`let`、`if`/`match`/`for`、lifecycleブロックは、そこではコンパイルエラーになる（`template:` に書く）。設定は、templateの選択や適用とは独立に、構築時にControl自身へ適用する。templateが適用される前も、Environmentのoverrideがtemplateを置き換えた後も有効である。したがって、Controlが唯一のfocus対象になり、プログラムからのfocusとTabの移動は、同じgot-focus/lost-focusを届ける。設定は、基底componentの `body:`、派生componentの `body:`、使用箇所の順に適用し、後の値が優先される。属性を書いた順序や、設定が読むフィールドに誰が初期値を与えたかは、この優先順位を変えない（Issue #462）。フィールドを読む設定はそのフィールドに追従する。フィールドが後で変わると設定を再適用し、構築時に使用箇所で指定した値を置き換える。

root要素を持つ `body: view!` は、通常のcomponentの合成のままである。componentは、root要素を持つ `body:` と `template:` のどちらか一方だけを宣言でき、両方は宣言できない。Controlから派生した宣言的な装飾には `template` を使わなければならない。Controlから派生したcomponentで、要素を持つ `body` を使うと、移行方法を示すエラーで拒否する。Layoutから派生した通常のcomponentは、引き続き `body` を使う。

## 3. contentの独立性

templateの宣言と、呼び出し側のcontentは独立している。

```rust
CustomButton {
    label: "OK"
    TextBlock { text: "logical content" }
}
```

templateの部分木がvisual rootになる。呼び出し側の裸の子は、有効な `#[content(...)]` が指定するフィールドに入り、`ContentControl` では唯一の論理 `content` になる。template rootになることはない。

templateの動的な子も、同じ有効なcontentの形の規則に従う。scalarのcontent先には、activeな要素がちょうど1つ必要である。collectionのcontent先は任意の数を受け付ける。`Layout` は特別なtemplateの置き場所ではない。どのcontrolも、`#[content(...)]` によってどちらの形も提供できる。

`Vec<Rc<T>>` のcontentフィールドを直接宣言する生成componentでは、1回の動的な更新は、完了後にそのフィールドのプロパティ変更を1回だけ公開する。効果は通常のsetterと同じである。継承しただけの `Vec<Rc<T>>` のcontentフィールドに動的な子を書くと、コンパイルエラーになる（[Issue #194](https://github.com/puchinya/elwindui/issues/194)）。

## 4. Core APIとEnvironmentの検索

既存の型付きの値は変わらない。

```rust
pub struct ControlTemplate<C: ControlExt + 'static> { /* private factory */ }

pub struct ControlTemplateContext<C: ControlExt + 'static> {
    pub control: Rc<C>,
    pub environment: EnvironmentContext,
}
```

フレームワークは、対象型 `C` ごとに、値が `Option<ControlTemplate<C>>` の型付きEnvironment枠を1つ提供する（[`theme_environment_spec.md`](theme_environment_spec.md) §2a）。

```rust
impl EnvironmentContext {
    pub fn set_control_template<C: ControlExt + 'static>(
        &self,
        template: Option<ControlTemplate<C>>,
    );
}
```

`Some` は、そのcontextでcomponentの既定templateを上書きする。`None` は、祖先の値を隠してcomponentの既定templateを選ぶ明示的な項目であり、ローカルの項目を取り除くものではない。検索は対象型の完全一致で行う。`ControlTemplate<Base>` が `ControlTemplate<Derived>` を満たすことはない。これは、正確な型をキーとするWinUIの暗黙的styleと同じである。

自身の既定templateを宣言しない生成Controlは、WinUIの派生controlが基底の既定styleを継承するのと同じく、最も近い生成祖先のcomponentが宣言した既定templateを継承する。継承したtemplateは、祖先のtemplate本体を派生した対象型で具体化したものなので、読み取り、書き込み、binding、再同期は派生instanceに作用する。継承できるのは、親の別名を `<alias>.<property>` の読み取りと `<alias>.set_<property>(...)` の書き込みだけで使う既定templateに限る。最も近い祖先のtemplateが別名をそれ以外の方法（methodの呼び出し、値としての使用）で使う場合、templateを持たないcontrolをそこから派生させるとコンパイルエラーになり、派生component自身のtemplateを宣言するよう求める。この分類は意図的に保守的である。派生型でもコンパイルできるはずの `Ext` traitのmethod呼び出しも、templateを継承不可にする（拡大は [#378](https://github.com/puchinya/elwindui/issues/378) で扱う）。WinUIではtemplateの論理がcontrolのclassにあり、一緒に継承される。ここでは、具体的な親の型を必要とする論理は、templateを継承可能に保つためにclass（例えば `on_apply_template`）へ置く（[#379](https://github.com/puchinya/elwindui/issues/379)）。自身のtemplateを宣言する派生componentは、基底の分類の影響を受けない。フレームワークまたはclassが管理する生のclassには、継承するcomponentの既定templateがない。

選択は、controlが最初にtemplateの適用に成功するときに評価する。適用は、明示的な `UIElement::apply_template()`、またはlayoutに参加する `measure()` の呼び出しで起きる。mountされていない、providerがない、適用をすでに開始または完了したcontrolは、templateを適用しない。

最初の適用での選択順は次のとおり。

1. `Self` の有効なEnvironment枠が `Some` を持つ場合、その値。
2. なければ、componentが宣言した既定template。
3. それもなければ、最も近い生成祖先の既定templateを `Self` で具体化したもの。

選ばれたfactoryは、有効なEnvironmentを受け取る。Environmentのoverrideが選ばれた場合、既定のfactoryは実行しない。

`UIElement::apply_template() -> bool` は仮想のclass methodで、既定の実装は `false` を返す。`Control` では、その呼び出しが最初の適用に成功したときだけ `true` を返す。mount前、型付きproviderがない場合、適用中の再入、適用の成功後、適用が最終的に失敗した後は `false` を返す。layoutに参加する `measure()` は、controlのtemplate rootを計測する前に、同じ適用を暗黙に行う。参加しない（例えばcollapsedの）measureは、templateを実体化しない。Controlでない要素は、既定の `false` の実装のままで、templateの状態を持たない。

## 5. lifecycleと所有

mountは、templateの選択より前に、有効なEnvironmentと型付きproviderを確立する。templateの実体化は遅延し、lifecycleは次のとおりである。

```text
logical construction
 -> effective Environment
 -> typed provider installation
 -> target wiring and on_mount
 -> template remains Unapplied
 -> first explicit apply_template() or participating measure()
 -> select Environment template or component default
 -> build ControlTemplateContext<Self>
 -> install the template root
 -> mount/wire template subtree
 -> on_apply_template
```

`on_mount` は、template rootがないまま完了することがある。実体化したtemplateを必要とするコードは、`on_apply_template` または明示的な `apply_template()` を使う。`on_apply_template` は通常のオーバーライド可能なmethodであり、rootを設定し、接続によって起きるmountのhookが完了した後に、ちょうど1回実行される。DSLのlifecycleブロックではない。そのpanicが、確定したrootを取り消したり、適用を再試行可能にしたりすることはない。rootの確定前のpanicは、そのcontrolのinstanceにとって最終的な失敗になる。

Environmentのtemplateの選択は、mount後、最初の適用前に変わった値を反映できる。適用が成功した後のEnvironmentの変更は、rootを置き換えず、factoryを再実行しない。

Windowをhostとするcomponentでは、`Window::new()` は最初の `show()` まで `Created` 状態に留まる。したがって、生成された `#[id]` の子のアクセサは、そのmountより前には使えない。mount前の論理contentは、初期の構築・contentの経路（例えば、対象の `content:` フィールドへ渡すコンストラクタのParam）で渡すので、対象はtemplateが選ばれる前にcontentを所有する。アプリケーションのコードが、`show()` の前に子のアクセサを読んでこのlifecycleを迂回してはならない。

## 6. ContentControlとContentPresenter

生の `ContentControl` のdirect modeは互換のままで、論理contentは直接のVisualの子でもある。template modeでは、論理的な所有を保ったまま、その直接のVisualの接続を取り除く。templateは、静的な `ContentPresenter` を0個または1個持てる。

- 0個: 論理contentは対象が所有し続けるが、表示されない。
- 1個: presenterがVisualの接続を所有し、論理的な親は対象のままである。

複数のpresenterと、`if`/`match`/`for` の領域の中のpresenterは、コンパイルエラーになる。contentの置き換えは、新しい接続を加える前に、古い論理・Visualの接続を外す。mount前のcontentは、この移行の後も残る。

## 7. 再利用可能なtemplate

名前付きの再利用templateは、通常のRust関数である。template専用の宣言属性やmarker structのAPIはない。

```rust
pub fn compact_button_template() -> ControlTemplate<CustomButton> {
    template_view!(|button: CustomButton| {
        Border {
            TextBlock { text: button.label }
        }
    })
}
```

この関数は、`EnvironmentContext::set_control_template` を含め、`ControlTemplate<CustomButton>` の値が必要なところならどこでも呼び出せる。

## 8. 削除・禁止した形

- `#[component_body_presentation]`
- templateの選択だけに使う、controlごとのEnvironment Key
- `#[component(template = key)]`
- instance単位のtemplateプロパティ、または実行時のtemplateの付け直し
- 基底型へのfallback・共変性
- TemplatePart、VisualStateManager、trigger、style、reflection、文字列検索、`Any` による対象の型消去、NativeControlのtemplate

旧来の `#[component(template = key)]` は、`template: template_view!(|alias: Self| { ... })` と `EnvironmentContext::set_control_template::<Target>(...)` への移行を案内する診断になる。単独のtemplateは、同じheaderで具体的な対象を使わなければならない。`Self` は、componentの既定template以外では無効である。
