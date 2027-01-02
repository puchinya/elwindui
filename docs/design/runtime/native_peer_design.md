# Native peerの設計（Issue #313）

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)、[`../../specs/dsl_spec.md`](../../specs/dsl_spec.md)、[`../../specs/macro_class_spec.md`](../../specs/macro_class_spec.md)。
関連設計: [`native_control_design.md`](native_control_design.md)、[`ui_tree_design.md`](ui_tree_design.md)、[`component_lifecycle_design.md`](component_lifecycle_design.md) §4g・§4i・§4j、[`rendering_design.md`](rendering_design.md)。
追跡Issue: [#313](https://github.com/puchinya/elwindui/issues/313)（CoreとWinUI3）、[#316](https://github.com/puchinya/elwindui/issues/316)（AppKit。D5を参照）。現在の状態は、ここではなく `docs/status/` に置く。

## 1. 問題と目標

#313より前は、各native組み込みcontrolが二重に存在した。Coreは `#[component(trait_only)] trait`（または `#[class(trait_only)]`）でinterfaceを宣言し、WinUI3とAppKitはそれぞれ具象の `struct_only` の実装を宣言した。`Button` と `Window` は、backendのコンストラクタABIがCoreのプロパティschemaを見つけられるように、`abi_props` も加えていた。facadeは、backendの具象型とそのコンストラクタABIを再exportしていた。影響を受ける組み込みcontrolは19個である。`NativeControl`、`Button`、`Window`、`CheckBox`、`RadioButton`、`Slider`、`ToggleSwitch`、`TextBox`、`TextArea`、`PasswordBox`、`Dropdown`、`DropdownItem`、`Menu`、`MenuBar`、`MenuItem`、`MenuBarItem`、`ScrollView`、`TabView`、`TabViewItem`。

目標: **Coreが、各native組み込みcontrolを、通常の具象Componentとして1回だけ宣言する。** backendが実装するのは*peer*だけである。peerは、Coreが定義したRustのtraitに従うnativeオブジェクトである。backendのpeerは、backendが登録したfactoryを通じて作る。その後、`trait_only`、`struct_only`、`abi_props` のmodeを取り除く。

既存の設計から保つ不変条件は次のとおり。

- Coreは、backendのcrateへの依存も、`#[cfg(target_os = ..)]` のcontrolの実装も持たない。
- `Rc` のVisual tree、weakな親へのリンク、`Window` が `UIElement` ではないことは変わらない。
- `ui/engine.rs` の `try_as_native_control() -> Option<&dyn Any>` と、`record_group_commands<H>` / `RenderTree::{new, reconcile}<H>` は変わらない。これらが、古い文書が `collect_render_items<H>` と呼ぶものの実際の実装である。
- native handleが、公開DSLのコンストラクタ引数になることはない。
- 自前描画のCoreの型（`VerticalLayout`、`TextBlock`、`Shape`、カスタムコントロールなど）はpeerを持たない。

## 2. 決定（2026-11-19に利用者が承認）

| # | 決定 |
|---|---|
| D1 | peerは**mount時に遅延して**作る。構築は、Coreの論理状態だけを保存する。`Window` は、最初の `show()`、またはnativeの状態を必要とする最初の操作で実体化する。 |
| D2 | peerのcontractは、**controlごとの型付きRust trait**を使う。共通の `NativePeer` に加えて `ButtonPeer`、`TextBoxPeer` などである。汎用のプロパティキーによる対応付けは採用しない。 |
| D3 | factoryがない、threadが違う、backend・controlが非対応の場合は、**診断付きのpanic**になる。黙ったfallbackはない。nativeのbackendの初期化の失敗は、引き続き `elwindui::init() -> Result` で返す。 |
| D4 | 提供は、子Issueを作らず、**#313の下の段階的なPR**で行う。部分的なPRは `Refs #313`、最後の削除のPRは `Closes #313` を使う。 |
| D5 | **範囲の修正（2026-11-20の利用者の決定）:** AppKitの完成、macOSでのコンパイル、macOSの実機のE2E、AppKit固有の安全性の修正は、[#316](https://github.com/puchinya/elwindui/issues/316) に移す。#313は、Coreのcontract、WinUI3、modeの削除を扱い、macOSでの実行なしに閉じる。Coreのcontractがbackendに依存しないままであるように、#313の各段階も、Coreのcontractの変更に合わせてAppKitのソースを保つ。ただし#313自体はそれを検証せず、AppKitの結果は、PASSではなく **DEFERRED → #316** と記録した。#316はその後、macOSの実機で検証した。これは、§9と§10の以前の「両方のbackend」という表現より優先する。 |

## 3. moduleの配置と依存のDAG

```text
elwindui-macros  <-  elwindui-core  <-  elwindui-backend-{winui3,appkit,gtk4}  <-  elwindui (facade)
                     ui::native            native_ui::*Peer impls + Factory
                     ui::controls::*       (no public Component structs)
```

- `elwindui_core::ui::native`（新規）が、peerのtrait、`NativePeerFactory`、registry、診断のhelperを所有する。
- `elwindui_core::ui::controls::*` が、具象Componentのstructを所有する。class-backedの `#[component] struct` + `#[component] impl`（PR #312の形）として書き、`#[prop]`/`#[content]` を1回だけ宣言する。
- backendは、`native_ui`（peerの実装になった）、`inner`、`host`、`render`、`ffi` を保つ。`native_ui -> inner -> host -> render -> ffi` の階層は変わらない。
- facadeの `elwindui::ui` は、Coreのcontrolとコンストラクタ ABI（`__elwindui_ctor_*`）をCoreから再exportする。backendの `native_ui` をglobで再exportすることはやめる。backend固有の `application`、`platform`、`backend` の別名は変わらない。

## 4. peerのcontract

```rust
// elwindui_core::ui::native (control-specific traits are added per stage PR)
pub trait NativePeer {
    /// Type-erased native handle for render/host reconciliation (backend `AnyView`).
    fn handle(&self) -> &dyn Any;
    fn measure(&self, available: Size) -> Size;
    fn apply_background(&self, background: Option<&Brush>) -> bool; // false = native failure
    fn set_tooltip(&self, tooltip: Option<&str>);
    fn supports_text_style(&self) -> bool;
    fn apply_text_style(&self, style: &CascadedTextStyle) -> bool;  // false = retry later
    /// Re-push the text style on every measure (AppKit `NSButton` loses attributed titles).
    fn refresh_text_style_on_measure(&self) -> bool { false }
    /// Detach native targets/subscriptions. Idempotent. After it, no callback may reach Core.
    fn dispose(&self) {}
}

pub trait ButtonPeer: NativePeer {
    fn set_text(&self, text: &str);
    fn set_enabled(&self, enabled: bool);
    fn set_role(&self, role: ButtonRole);
    fn set_is_default(&self, is_default: bool);
    fn set_on_click(&self, callback: Option<Box<dyn Fn()>>);
}
// TextBoxPeer, CheckBoxPeer, ... DropdownPeer, ScrollViewPeer, TabViewPeer, WindowPeer
// MenuItemPeer, MenuPeer, MenuBarItemPeer, MenuBarPeer (not NativePeer: no measure/handle)
```

規則は次のとおり。

- `NativePeer` は、既存の `NativeControl` の範囲（背景、tooltip、text style、計測、handle、破棄）だけを扱う。accessibilityの意味は、Coreが所有する、`UIElement` の組み込みの意味のままである。backendのhostが以前と同じく投影するため、peerはaccessibilityのmethodを持たない。control固有のtraitは、そのcontrolの公開プロパティと、OS→Coreの通知だけを加える。
- peerのtraitは、`#[component(trait_only)]` ではなく、通常のRustのtraitである。`elwindui-core` で `pub` なのは、backendが別のcrateにあるためだけである。DSLの公開面ではなく、backendの実装者向けの公開面である。
- peerの各setterは、**Coreの論理値**を受け取る。Theme、semantic brush、text styleの解決はCoreに残り、backendは値をnativeのものへ変換するだけである。
- 自然サイズは `NativePeer::measure` から得る。Arrangeは、引き続きhostの差分反映を通じてboundsを適用する。

### 4.1 factoryとregistry

```rust
pub trait NativePeerFactory {
    fn backend_name(&self) -> &'static str;
    fn create_button(&self) -> Rc<dyn ButtonPeer> { unsupported(self.backend_name(), "Button") }
    // one method per peer kind; default bodies panic via `unsupported`
    fn create_window(&self, owner: WindowPeerOwner) -> Rc<dyn WindowPeer> { unsupported(..) }
}
pub fn register_native_peer_factory(factory: Rc<dyn NativePeerFactory>);
pub fn clear_native_peer_factory();
pub fn has_native_peer_factory() -> bool;
/// Panics with the D3 diagnostic when this thread has no factory.
pub fn create_native_peer<R>(control: &'static str, create: impl FnOnce(&dyn NativePeerFactory) -> R) -> R;
```

- registryは、`graphics/text.rs` の `TEXT_BACKEND` の先例に従う、**UI threadのthreadローカル**である。backendの `init()` は、`elwindui::init()` を呼んだthreadにfactoryを登録する。登録したことのないthreadは「factoryなし」になる。
- 再登録は、そのthreadのfactoryを置き換える。これはテストのために許可し、本番では起きてはならない。すでに存在するpeerは、それを作ったfactoryを保つ。
- UI thread上の複数のWindowは、1つのfactoryを共有する。
- テストは、テストのthreadごとにmockのfactoryを登録して分離する（libtestは、各テストを自身のthreadで動かす）。
- GTK4は、`create_*` methodを1つもoverrideしないfactoryを登録する。このため、すべての実体化が、明示的な「unsupported」の診断でpanicする。

### 4.2 失敗の境界（D3）

| 条件 | 挙動 |
|---|---|
| このthreadにfactoryがない状態での実体化（`init()` の前、または違うthread） | controlの型、thread id、「call elwindui::init() on the UI thread first」を示す `panic!` |
| factoryがcontrolに対応しない | backendとcontrolを示す `panic!`（`unsupported`） |
| backendの中でnativeオブジェクトの作成に失敗 | backendが、nativeのエラー（HRESULT / ObjCの例外の文字列）でpanicする。再試行も、fallbackのpeerもない |
| nativeのbackendの初期化に失敗 | 変更なし。`elwindui::init()` は `Err(InitError)` を返し、factoryを登録しない |

構築はfactoryに触れない（D1）ため、これらの理由でpanicすることはない。このため、Coreだけの単体テストは、hostにmountしない限り、factoryなしでcontrolを構築できる。

## 5. CoreのComponentの格納領域とデータの流れ

- `NativeControl` は `#[component(inherits UIElement, abstract_class)] struct NativeControl` になる。`#[prop] background`、`#[prop] tooltip`、非公開の `peer: OnceCell<Rc<dyn NativePeer>>`（最大1回だけ設定する。これにより `try_as_native_control` がhandleの借用を返せる）、`construct` で `__self_weak` から取得する `self_weak: Weak<dyn NativeControlExt>` を持つ。
- `NativeControl::construct(peer: Option<Rc<dyn NativePeer>>)` は内部のものである（コンストラクタの入力ではない）。`None` は遅延の経路であり、すべての組み込みcontrolが使う。`Some(peer)` は、作成済みのpeerを設置する。移行が完了してからは、これを使う組み込みcontrolはない。
- 実体化は、`self_weak` を通じて、最も派生したcontrolの `#[doc(hidden)] #[overridable]` のhook `__create_native_peer` と `__initialize_native_peer`（§6）に届く。基底の格納領域の上で動くmethodは、自力ではoverrideへ配送できないためである。
- 各具象controlは、自身の型付きの枠を保存する。例えば `peer: RefCell<Option<Rc<dyn ButtonPeer>>>` である。実体化のとき、同じ `Rc`（upcastしたもの）を `NativeControl` の枠に渡す。論理的なpeerは、Componentごとにちょうど1つである。
- **setterの流れ（プロパティごとに1つの経路）:** Coreのsetter → 論理値を保存 → peerがあれば値をpeerへ送る → サイズに影響するプロパティなら計測を無効にする。プロパティの解除は、解除された値またはPlatformDefaultの値を送る。nativeへの効果がないPropは、peerに届かない。
- **送信の失敗:** nativeで失敗しうるpeerのmethodは、`bool` で報告する（`apply_background`、`apply_text_style`）。Coreは、拒否された値を適用済みとして記録しない。論理値を保留のままにし、peerが `true` を返すまで、以降の計測パスの先頭のたびに、現在の論理値を再び送る。新しい設定・解除は、保留中の値を置き換える。計測が、再試行を強制するために自身を無効にすることはない。このため、恒久的に失敗するnativeの呼び出しのコストは、layoutパスごとに1回であり、無限に繰り返さない。`()` を返すpeerのmethodは、結果を待たない。そこでのnativeの失敗は、backendが記録するか無視する。再入した送信に追い越された送信の結果は、記録しない（§6、最後の書き込みが優先）。
- **双方向のプロパティ（OS→Core）:** peerは、実体化のときにCoreが設置したcallbackで報告する。Coreは、保存した値と比較する。値が変わっていれば、Coreはそれを保存し、`on_change`・バインディングの通知を1回発生させる。Coreはそれをpeerへ送り返さないため、折り返しはない。プログラムからのsetterは、peerへ送り、OSの変更通知を起こさない。プログラムからの設定で変更イベントを発火するnative widgetを使うbackendは、それを抑止しなければならない。
- **routed event:** nativeのactivation（例えばButtonのクリック、UIA/AXの `Activate` の操作）は、Coreが設置したcallbackを1回呼ぶ。そのcallbackがrouted eventを配送する（`dispatch_routed(.., "on_click", ..)`）。利用者の `#[routed] on_click` のhandlerは、Coreのrouted eventの表に残る（`register_routed_handler`）。
- `NativeControl` の `try_as_native_control` は、peerが実体化済みなら `peer.handle()` を、そうでなければ `None` を返す。`record_group_commands<H>` は `downcast_ref::<H>()` を保つ。間違った `H` は、現在の挙動どおり、そこで黙って不一致になる。`handle()` がbackendの `AnyView` でないpeerはbackendのbugであり、backendのhostのdebug assertionで検出する。

## 6. lifecycleと所有

```text
Created --mount (host bindings installed)--> Realized --unmount--> Realized(detached) --remount--> (same peer)
   |                                              |
   +--------------------- Drop ------------------+--> dispose() (exactly once)
```

- **実体化の入口**は、冪等な `NativeControlExt::__native_peer()` であり、`measure_override` と `try_as_native_control` の先頭で呼ぶ。どちらも、hostのlayoutまたは描画の収集に参加するcontrol、つまりbackendのhostの下にmountされたcontrolに対してだけ動く。このため、別のmount hookなしに、D1の「mount時」の実体化になる。mount hookは採用しなかった。Visualの親への接続は、hostのない木（Coreの単体テスト、切り離した部分木）でも起き、factoryが必要になってしまうためである。backendの `__IntoAnyView::into_any_view`（後述）も、handleを外へ渡すため、実体化を行う。
- **実体化は固定の2段階の手順**であり、`__native_peer()` が1回だけ実行する。
  1. `owner.__create_native_peer()`（最も派生したoverride）が、factoryの `create_*` を呼び、型付きのpeerをcontrol自身の `OnceCell` に記録する。状態の送信もcallbackの設置も行わない。
  2. `NativeControl` が、upcastしたpeerを自身の `OnceCell` に保存し、基底の論理状態（`background`、次に `tooltip`）を送る。text styleは取得型であり、同じ計測パスが送る。
  3. `owner.__initialize_native_peer()`（最も派生したoverride。既定は何もしない）が、control自身の論理状態を送り、OS→Coreのcallbackを**最後に**設置する。

  accessibilityの意味はCoreが所有するため、送信は不要である。呼び出し側（計測または描画の収集）は、実体化したpeerで処理を続ける。
- **実体化中の再入:** 状態を送る前に、両方の `OnceCell` を設定する。段階2〜3の間に再入したsetterは、値を保存し、直接peerへ送る。以下の「最後の書き込みが優先」の規則を適用する。再入した `__native_peer()` は、設置済みのpeerを返し、別のpeerを作ることも、初期化を再び実行することもない。callbackは最後に設置するため、段階3が終わる前にOSのイベントがCoreに届くことはない。実体化の中のpanicは、UI threadの致命的なエラーであり、回復できない。`__native_peer()` は、手順全体の間、所有者を強参照で保持する（`self_weak` を強くする）。
- **unmount**は、native widgetをhostから切り離すが（hostの差分反映）、**peerは保つ**。再mount、表示・非表示、Collapsed・inactive、TabViewのページの非活性化で、peerを作り直すことはない。
- CoreのComponentの**Drop**は、`dispose()` を1回呼ぶ。これは、nativeのtargetとcallback registryの項目の登録を解除する。その後、peerの `Rc` の破棄がnativeオブジェクトを解放する。
- **所有の循環を作らない:** Coreがpeerに渡すcallbackはすべて `Weak<Self>`（`__self_weak` から得る）をcaptureし、`Rc` をcaptureすることはない。所有者が破棄されると `upgrade()` が失敗し、callbackは何もしない。`dispose()` の後に届いたnativeのイベントは、backend（registryの項目がない）とCore（参照を強くできない）が捨てる。これは、`owner_rc()` を強参照でcaptureし、WinUI3ではglobalなUI callbackの項目を登録解除しなかった、以前のButtonの `on_constructed` を置き換える。
- **実行中のcallback:** Coreのcallbackは、利用者の `set_on_click` のようなoverrideを含む他の何よりも**先に** `Weak` を強くし、戻るまでその強参照を保つ。このため、古いcallbackは何も実行せず、handlerがcontrolを木から取り除いても、配送の途中で破棄されることはない。破棄（と `dispose()`）は、callbackが戻った後に起きる。backendは、`dispose()` が再入して動いた場合でも、呼び出しの間、配送中のclosureと、それを配送するnativeオブジェクトを生かさなければならない。WinUI3はすでにそうしている。`invoke_ui_event_callback` とclickの配送処理は、呼び出す前に `Rc` をcloneする。AppKitでは、`ButtonTarget::perform` が、ivarのcallbackの間、targetを保持する。Coreの所有者への恒久的な強い循環は、引き続き禁止する。
- **置き換えられたnativeの登録**は、`dispose()` のときだけでなく、置き換えたときに解放する。例えば、WinUI3のEnterのacceleratorのcallbackの項目は、`is_default` が切り替わるときに登録を解除する。このため、切り替えを繰り返しても、callback registryの大きさは一定である。
- **再入:** Coreは、peerの呼び出しや利用者のcallbackをまたいで `RefCell` の借用を保持することはない。呼び出しを守る条件の中の一時的な借用も含む。cacheした状態との比較は、先に独立した文で計算する。peerのcallbackは、借用し、必要なものをcloneし、借用を解放し、それから配送する。既存のTabViewの選択の規律を、すべてのpeerに適用する。
- **最後の書き込みが優先（再入するsetter）。** 送信の途中に（外側がAを送信し、内側がBを送信する）、peerがCoreのsetterへ同期的に再入することがある。Coreは、2つのnativeの呼び出しがどの順序で完了するかを仮定せずに、次を保証する。
  1. **論理状態**は、最後に保存した値（B）である。すべてのsetterは、送る前に保存する。
  2. **所有者側の派生状態**（accessibilityのlabelと `disabled`、layoutのinvalidation）は、setterの引数からではなく、peerの呼び出しが戻った後に、保存した論理値から計算する。外側の `set_text(A)` が戻った後、labelはBである。再入した `set_enabled(false)` を伴う外側の `set_enabled(true)` が戻った後、`disabled` は `true` である。
  3. **失敗しうる送信の結果にはversionを付ける。** 各controlは、失敗しうるプロパティ（`background`、text style）ごとにgenerationのcounterを持つ。送信は、peerを呼ぶ前にそれを加算し、自身の値を記憶する。呼び出しが戻ったとき、counterが変わっていない場合だけ、結果を記録する（`background_pending`、適用済みtext styleのcache）。そうでなければ結果は古い。古い外側のnativeの呼び出しが、新しいものの後に完了した可能性があるため、結果を捨て、代わりにプロパティを要更新とする（`background_pending = true`、適用済みtext styleのcacheを消す）。text styleのcacheのinvalidation（例えば `reapply_text_style`）も、counterを加算する。
  4. **収束:** 次の計測パスが、最新の論理値を1回送り直す。再入して動いたsetterが、すでにlayoutを無効にしているため、そのパスは予約されている。それ以上の再入がなければ、そのパスでcounterは安定し、状態が落ち着く。このため、無限に繰り返すことはない。

  結果を待たない送信（`set_text`、`set_enabled`、`set_tooltip` など）は、結果を返さず、generationを必要としない。再入して重なった後のnativeの最終値は、backendの責務である。nativeの呼び出しが同期的にイベントを起こしうるbackendは、そのイベントを配送する前に、自身のnativeの書き込みを終えなければならない。

  必須のCoreのmockテスト（同期的に再入するmockのpeer）:
  - `apply_background(A)` → `set_background(B)` → `apply(B) = false` → `apply(A) = true`: Bは保留のままであり、次の計測パスで再び送られ、その後、状態が落ち着く。
  - `apply_text_style` が、styleの変更と `set_text` に再入する: panicせず、次の計測パスの後、最新のstyleが最後に送られたものになり、その後cacheが落ち着く。
  - `set_text(B)` に再入するpeerの `set_text(A)` の後、label = Bである。`set_enabled(false)` に再入するpeerの `set_enabled(true)` の後、`disabled = true` である。

## 7. Window

- `Window` は、`UIElement` でないrootのままである。Coreが、具象のroot class `Window`（`inherits` のない `#[component] struct Window`）を所有する。title、menu bar、content、透明、常に手前、1回だけの初期bounds、両方のlifecycle handlerを論理状態として持ち、`peer: OnceCell<Rc<dyn WindowPeer>>` を加える。`#[prop]`/`#[content]` のschemaと `__elwindui_ctor_Window` は、Coreで1回だけ宣言する。backendは、公開の `Window` 型を宣言しない。
- root classの、自身を返すアクセサは、（`UIElement` だけでなく）すべてのroot classで `as_ui_element` である。class macroは、rootの固有methodとしてもそれを出力する。このため、生成された `component X inherits Window` は、`WindowExt` がscopeになくても `as_window()` を解決できる。
- `WindowPeer`（`elwindui_core::ui::native`）は、`NativePeer` ではない別のtraitである。`show`、`hide`、`close`、`activate`、`close_active_popup`、`set_title`、`set_menu_bar`、`set_content`、`set_transparent`、`set_always_on_top`、boundsの4つのgetterとsetter、`set_bounds`（既定は4つの辺を順に設定）、`set_close_request_handler`、`set_bounds_changed_handler`、`configure_floating_host`（既定は `Ok(())`。Dockingが使う）、`dispose` を持つ。`NativePeerFactory::create_window(owner: Weak<dyn WindowExt>)` がそれを作る。`owner` は最も派生したWindow（`__self_weak`）であり、既定の本体は `Window` を非対応として報告する。
- `set_menu_bar` は、実体化した `Option<Rc<dyn MenuBarPeer>>`（§7c）を受け取る。`None` は現在のmenu barを外す。backendは、前のmenu barをnativeの親から外してから、新しいものを付ける。Coreは、`MenuBar` を送るときに実体化し、backendは、peerを自身のmenu barのpeerへdowncastする。`set_content` は、要素を直接受け取る（`Option` ではない）。現在、CoreがWindowのcontentを消すことはない。
- **実体化**は、次の最初のもので1回だけ起きる: `show()`、`set_content()`、論理値が一度も設定されていないboundsのgetter、`__configure_floating_host()`。`set_content` が実体化するのは、contentをhostに載せることで、contentのmountが依存するnativeのhostの機能（focus、accessibility、invalidation、ショートカットの収集）が設置されるためである。これは、`mount()` より前にcontentを設定する、生成されたWindowの、#313より前の時期を保つ。contentのない裸の `Window::new()` は、表示されるまでbackendに触れない。実体化の前、getterは論理値を返し、`hide`、`close`、`activate`、`unmount_override` は何もしない（実体化していないWindowにnative windowはない）。
- **実体化の順序**は§6に従う。factoryで作り、論理状態（title、menu bar、透明、常に手前、設定されたboundsの辺、次にcontent）を送り、**最後に**close要求とboundsの変更のhandlerを設置する。値は、peerの各呼び出しの前に、`RefCell` からcloneする。
- **未設定と明示的な値:** titleは `Option<String>` である。未設定のtitleは送らないため、プラットフォームの既定のtitleのままになる。明示的な `set_title("")` は、他の値と同じく送る。boundsの辺は、設定されたときだけ送る。
- **native windowがまだ受け取れないbounds:** nativeのbounds APIが一時的に使えないことのあるbackendは、送られた辺を捨ててはならない。WinUI3のpeerは、`AppWindow` が使えない間に要求された（またはnativeの呼び出しが失敗した）辺を保留する。getterは保留中の値を報告し、`AppWindow` が使えるようになり次第、1回の `MoveAndResize` で適用する。遅くとも `show()` の中で、`Activate()` の前と後に適用する。各要求はgenerationのcounterを加算する。flushは、自身の `MoveAndResize` の途中に要求が再入しなかった場合だけ、保留中の辺を消す（`AppWindow.Changed` はboundsのhandlerを同期的に動かしうる）。このため、古い成功が新しい要求を捨てることはない（§6）。AppKitの `NSWindow` は常に存在するため、保留の状態は不要である。
- `WindowLifecycleHost` はCoreのtraitのままであり、Coreの `Window` が実装する。各handlerは論理的に保存し、実体化したときにpeerへ送る。close要求のcontract（§4i）は変わらない。`Weak` の所有者、`bool` = 受理または所有者なし、mountは連鎖の後にhandlerを設置し、unmountは連鎖の前に消す。Coreの `Window` の**Drop**は、`WindowPeer::dispose()` を1回呼ぶ。これは両方のhandlerを消すため、以降、nativeのcloseやboundsのイベントがCoreに届くことはない。
- 保持のregistryは、backendローカルのままである（§4j）。backendの `app::retain_window` は、最初の表示で `owner` を強くし、nativeのcloseで解放する。WinUI3の `framework_initiated_close` の再入の保護と、AppKitの `windowShouldClose:`/`windowWillClose:` の分割は、backendの `WindowPeer`（`InnerWindow`）に残る。
- Dockingのfloating hostは、Coreの `Window` を、`#[doc(hidden)]` のhook `__set_bounds`（backendが `WindowPeer::set_bounds` をoverrideする場合は1回のnative操作）と `__configure_floating_host` とともに使う。
- 生成されたhost合成のWindowは、`#[overrides] show/hide/close/mount_override/unmount_override` を保ち、backendの `struct_only` ではなく、Coreの `Window`（通常のclass-backedの基底）へ連鎖する。
- テスト: 保持のregistryを模したCoreのmockの `WindowPeer` が、handlerより前に状態を送る1回の実体化、`set_content` による実体化、最初の表示での保持と呼び出し側の破棄、非表示と再表示、表示しないままのclose、`Weak` のhandlerを通じたnativeのclose（受理、1回だけの解放、再入するclose）、所有者のないhandler（`false`）、handlerを消す前のpopupの破棄、1回だけの `dispose`、非対応・backendなしのpanicを対象とする。WinUI3のhostされたXAMLの回帰テストは、実際のAppWindowでの保持、非表示、再表示、closeを対象とする。

## 7b. 単純な入力control（段階③）

- `CheckBox`、`RadioButton`、`Slider`、`ToggleSwitch`、`TextBox`、`TextArea`、`PasswordBox` は、Coreの具象Component（`#[component(inherits NativeControl, sealed)]`）である。それぞれが、自身の型付きpeer（`CheckBoxPeer`、`RadioButtonPeer`、`SliderPeer`、`ToggleSwitchPeer`、`TextBoxPeer`、`TextAreaPeer`、`PasswordBoxPeer`）と `NativePeerFactory::create_*` methodを持つ。`#[prop]` のschema、コンストラクタABI、accessibilityの意味は、Coreだけにある。backendが持つのは、既存の `Inner*` widgetの上の `pub(crate)` のpeerだけである。
- 実体化は§6に従う。段階3は、controlの状態を送り（sliderは値より先に範囲、テキストフィールドは文字より先に属性）、最後にnativeのcallbackを設置する。callbackは、それぞれ `weak_native_callback` で作る（`Weak` のノードを、呼び出し全体の間強くし、sealedなcontrolへdowncastする）。`dispose()` は、すべてのcallbackを何もしないものに置き換える。
- **backendのcallbackの所有:** `Inner*` の入力widgetが行うnativeのイベントの登録は、すべてそのwidgetが所有する（WinUI3は `UiCallbackRegistryOwner`）。このため、peerを破棄するとcallback registryが元の状態に戻る。widgetは、先に `Rc` をcloneして借用を解放してから、callbackの枠を呼び出す。callbackが最後の所有者を解放し、その `dispose()` が同じ枠を置き換えることがあるためである。AppKitのtargetとdelegateは、`ButtonTarget::perform` と同じく、呼び出しの間、自身を保持する（`_in_flight`）。WinUI3のhostされたテストは、自身のnativeのイベントの中から各peerを解放し、registryが元の状態に戻ることと、古いイベントが何もしないことを確認する（AppKit: #316）。
- **双方向（§5）:** プログラムからのsetterは、通知せずに、保存し、送り、意味を更新する。nativeの変更callbackは、保存した値と比較する。等しい値は折り返しなので捨て、そうでなければ、Coreは送り返さずに（ページを表示させるTabViewを除く。§7c）、保存し、意味を更新し、1回通知する。値を変えるaccessibilityの操作（CheckBox・ToggleSwitchの `Activate`、Sliderの `SetValue`/`Increment`/`Decrement`、RadioButtonの `Activate`/`Select`、TextBox・TextAreaの `SetText`）は、利用者による変更である。widgetへ送り、値が変わっていれば1回通知する。
- **Sliderのaccessibility:** `SetValue`/`Increment`/`Decrement` は、比較の前に、要求された値を現在の `min..=max` に制限する（widgetがdragを制限するのと同じ。NaNは境界になる）。結果が変わらない場合（`SetValue(current)`、`max` での `Increment`、`min` での `Decrement`）は、何も送らず、何も通知しない。このため、論理値、accessibilityの範囲、通知する値が、範囲を外れることはない。
- **Sliderのstep（#321）:** stepの規則はCoreが所有する（`ui_spec.md` のSliderの `step`）。stepは、有限かつ正のときだけ有効であり、それ以外の場合、sliderは連続である。`snap(v)` は、`v` を `low + k × step`（`low`/`high` = `min`/`max` の小さいほう・大きいほう）へ丸め、`low..=high` の内側に保ち、`high` のほうが近ければそれを優先する。このため、stepで割り切れない `max` にも到達できる。snapするのは、利用者による変更だけである。
  - peerが報告したnativeの変更は、snapする。snapした値が報告と違う場合、Coreは、CheckBoxの `Indeterminate` の補正と同じく、`set_value` で送り返す（プログラムからの設定で、折り返しなし）。その後、双方向の規則が、snapした値を保存した値と比較する。
  - accessibilityの `SetValue(v)` は `snap(v)` を適用する。`Increment`/`Decrement` は `snap(value ± d)` を適用し、`d` = step（連続のときは1）である。
  - プログラムからの `set_value` と `set_step` が、保存した値を変えることはない。
  - `SliderPeer::set_step(Option<f32>)` が受け取るのは、正規化したstepだけである（不正な値は `None`）。範囲の後、値の前に送る。peerは、nativeの操作感を調整するだけである。WinUI3は、`StepFrequency`/`SmallChange` をstepに設定する。連続のときは、`StepFrequency` を範囲の1/10000に設定し（toolkitの既定の1を上書きする。既定では、0..1のsliderがすべて両端に吸着した）、`SmallChange` = 1を保つ。`min`/`max` が変わると、これらを再計算する。AppKit（`NSSlider`）にはstepのAPIがない。ポインタによる変更はCoreの補正に頼り、stepが設定されている間、キーボードのコマンド（`moveRight:`/`moveUp:`/`moveLeft:`/`moveDown:`）は、ちょうど1 stepだけ動く（#341）。連続のsliderは、nativeの増分を保つ。
  - accessibilityの `ValueRange.step` は、有効なstepを公開する。
- **`Indeterminate` からのCheckBox:** `Indeterminate` を表示しているboxを利用者がクリックすると、`Checked` になる（`ui_spec.md`）。Coreは、これを変更callbackで強制する。toolkit自身の切り替えがどの状態を報告しても（WinUI3の3状態の切り替えは `Unchecked` を報告する）、Coreは `Checked` を保存し、widgetへ1回送り返し、1回通知する。
- **RadioButtonのgroup**は、Coreが、UI threadごとに1つの、`Weak` のメンバーのregistryで所有する。選択は、そのボタンをcheckし、groupの他の生存中のメンバーをuncheckし、状態が変わったメンバーにだけ通知する。peerは、状態の表示とactivationの報告だけを行う。`group` の変更は、登録を移す。ボタンは、以前のgroupの一覧を離れ（空のgroupは取り除く）、二重に登録されることはなく、`""` はすべてのgroupを離れる。check済みのボタンがgroupに加わると、`set_checked(true)` と同じく、自身のcheckを保ち、groupのcheck済みのメンバーをuncheckする。このため、groupが2つのcheckを示すことはない。変更callbackは再入して別のメンバーを選択してもよい（§6の、最後の書き込みが優先）。そのとき外側の選択は止まる。自身のボタンがuncheckされた後は、それ以上メンバーをuncheckせず、もうcheckされていないボタンに `on_change(true)` を送らない。このため、各メンバーの最後の通知は、その最終状態と一致する。
- **TextBoxの確定:** peerの `on_submit`（Enter）は、TextBoxのノードから、`Key::Enter` でrouted `on_key_down` を配送する。WinUI3のpeerは、`KeyDown` のhandlerを1回だけ登録し、callbackを枠に保存する。このため、置き換えや解除がnativeのhandlerを追加することはない。
- **プラットフォームの既定値:** 作者が設定していない値は送らない。`TextBox::text_alignment` と `PasswordBox::reveal_enabled` は `Option` なので、設定されるまでプラットフォームの既定値のままになる。
- **PasswordBox**は、値を公開しない。accessibilityの `value` を持たず、記録もせず（mockは長さだけを記録する）、assertionのメッセージにも内容を含めない。
- AppKitの違いはpeerに留まる。`CheckBox`/`RadioButton`（`NSButton`）は、計測のたびにtext styleを送り直し（`refresh_text_style_on_measure`）、`TextArea` は、`NSScrollView` に載せたtext viewを通じて計測する。

## 7c. コンテナとmenu（段階④）

- `Dropdown`、`ScrollView`、`TabView` は、`NativeControl` を継承するCore所有のComponentであり、型付きpeerの `DropdownPeer`、`ScrollViewPeer`、`TabViewPeer` を持つ。`DropdownItem`、`TabViewItem`、`Menu`、`MenuItem`、`MenuBar`、`MenuBarItem` は、`UIElement` の基底を持たないCore所有のComponentである。すべて `sealed` であり、以前のbackendの型とその `struct_only` の実装はなくなった。
- **項目の一覧はCoreの状態である。** `Dropdown::items`、`TabView::children`、`Menu::items`、`MenuBar::items` は、Coreの型の `ChildList` であり、Coreの型が `ListExt` を実装する。一覧が変わるたびに、実体化したpeerへ**順序付きの一覧全体**を送る。peerはidentityで差分反映し、nativeの一覧は、必ず送られた順序で終わる（保持した項目の前への挿入と並べ替えを含む）。nativeの一覧が追加と削除しかできないpeerは、Coreの `reconcile_ordered_peers` を使う。新しい項目を末尾に追加するだけでよい間は、保持した項目に触れない。そうでなければ、すべての項目を取り除き、順に追加し直す。
- **1つの項目は、一覧に最大1回だけ現れる**（`ui_spec.md` の項目一覧の規則）。nativeの項目は、2か所に置けないためである。`Menu`、`MenuBar`、`TabView` は、変更の前に、`ChildList::assert_absent`（`add`/`insert`）と `assert_distinct_items`（`TabView::set_children`）でこれを確認し、一覧の名前を示す診断でpanicする。`reconcile_ordered_peers` は、規則を破った一覧に対しても範囲外を参照することはなく、全体を作り直す経路を取る。
- **Dropdown:** 実体化は、項目の文字列、選択中の添字、`enabled`、最後に変更callbackを送る。一覧が変わるたびに、文字列を送り、その後、保存した選択を送る。作り直したnativeの一覧は、選択を失うためである。利用者の選択は、§5の双方向の規則に従う。保存した添字の折り返しは捨て、新しい添字は保存し、accessibilityの `value`（選択中の項目の文字列）とし、1回通知する。`DropdownItem` はpeerを持たず、一覧を送るときに `text` を読む。
- **ScrollView:** Coreは、`content` と両方のスクロール軸（既定は垂直だけ）を保つ。実体化は、軸、次に保存したcontentを送る。`ScrollViewPeer::set_content(content, owner)` は、contentを、backendの入れ子のtree hostに載せる。このhostが、載せたcontentのlifecycleを所有する（contentの置き換えは、先に以前の木を退役させ、再入した要求は最新のものを残す）。Coreは、構築時に、peerがあれば `peer.unmount_content()` を呼ぶunmount hookを1つ設置する。このため、実体化していないScrollViewは、何も載せず、何も退役させない。
- **TabView:** Coreが、項目の一覧、`selected_index`、削除後の**選択の方針**（`ui_spec.md` のTabView）を所有する。選択中のtabはidentityで維持し、それが取り除かれた場合は、同じ添字に来たtab、または新しい最後のtabを選択する。`TabViewPeer::set_items(items, owner)` は、`Rc::as_ptr` のidentityでtabの差分を反映する。取り除かれたtabは、nativeのtabを取り除く前に、contentを退役させる（popup、unmount、nativeの切り離し）。新しいtabは、項目のcontentのためのhostを得る。保持したtabは、自身のcontentのhostを持ったまま、送られた位置へ**移動**する（並べ替えがcontentを退役させたり、載せ直したりすることはない）。すべてのtabの見出しを更新する。一覧の後、Coreは保存した選択を送る。nativeのTabViewは、追加・閉じる操作を持たない（Issue #334）。それらの要求は `CustomTabView` が所有する。
  - `set_items` の中（contentの `on_unmount` hook）から再入して行われた一覧の変更は、Coreの一覧と、peerの保留中の一覧だけを更新する。peerは、新しい一覧が届かなくなるまで差分反映を繰り返し、最終的な選択を適用するのは、Coreの**最も外側**の送信だけである（§6の、最後の書き込みが優先）。
  - Coreは、変更の完了後に、最後に報告した添字と比較して、選択の変更を `on_select`（`selected_index` のバインディングの書き戻しと共有）へちょうど1回報告する。プログラムからの `set_selected_index` は、その添字を更新し、報告しない。
  - 利用者の選択は、クリックでもaccessibilityの操作でも、Coreの同じ処理を通る。peerはページを表示せずに添字を報告し、Coreがそれを保存し、`set_selected_index` でpeerに表示させ（そのtabのcontentのhostを活性化する）、その後に通知する。古いページを隠すとfocusのハンドラーが実行されるため、先に保存する。これにより、ハンドラーが選んだtabは優先し、ハンドラーがtabを追加・削除しても利用者の選択は残る。保存した添字の折り返しは捨てる。peerは、自身の構造の変更またはプログラムからの変更によってnative controlが選んだ選択を、報告しない。表示中の項目の見出しの変更は、`Weak` のlistenerを通じて `set_tab_header` へ転送する。
  - Coreは、ScrollViewと同じ種類の、`peer.unmount_content()` を呼ぶunmount hookを設置する。
- **menu:** `MenuItemPeer`、`MenuPeer`、`MenuBarItemPeer`、`MenuBarPeer` は、`NativePeer` ではない（計測もhandleもない）。menuのオブジェクトは、必要になったとき、つまりbackendが初めてnativeに表示するときに、`__menu_peer_of` / `__menu_bar_peer_of` を通じて実体化する。実体化した `Window` がmenu barを送るとき、またはnativeのcontext menuである。menuを実体化すると、各項目のpeerを1回実体化する。`MenuItem` のpeerは最大1つであり、そのpeerが接続されるnativeの親は最大1つである（後述の単一の親の貸し出しを参照）。custom描画のcontext menuは、論理状態を読み、peerを実体化しないため、backendを必要としない。nativeのactivationは、`Weak` のcallbackを通じてCoreの `MenuItem::select` を呼ぶ。`MenuItem` を破棄すると、そのpeerを破棄する。
- **単一の親の貸し出し（Issue #323）:** `MenuItem` は最大1つの `Menu` に、`MenuBarItem` は最大1つの `MenuBar` に、`TabViewItem` は最大1つの `TabView` に属する（`ui_spec.md` §9）。項目は、所有者へのCoreの `Weak` を持つ（強い循環を作らず、所有者が破棄されると貸し出しが解ける）。`add`/`insert`/`set_children` は、一覧、listener、選択、nativeの変更の前に貸し出しを確認し（`set_children` は、先にすべての新しい項目を確認し、呼び出し全体を拒否する）、その後に取得する。確認は、peerの有無に依存しない。`remove`/`remove_at`/`clear` が貸し出しを解くのは、一覧の送信がnativeの項目を切り離すか、tabのcontentを退役させた後だけであり、所有者がまだ保持し、最終的な一覧にない項目に限る。このため、再入した送信が、同期の途中で項目を別の親へ渡すことはない。contentのunmount hookから再入して行われた `TabView` の削除は、取り除いたtabを待避させるだけである。backendは、入れ子の一覧を単に予約することがある（WinUI 3の `TabViewState::rebuild`）ため、待避したtabは、TabViewの最も外側の一覧の送信が戻ったときに解く。取り除かれた `TabViewItem` は、変更listenerも失い、保持した項目はそれを保つ。unmountは貸し出しを解かない。これは、親ごとのpeerではなく、構造的な所有の規則である。代理のpeer、peerの対応表、複製、globalなregistryはない。1つの `Menu` モデルを複数の要素のcontext menuとして再利用することには影響しない。WinUI 3のnativeのcontext menuは開くたびに新しいflyoutを構築し、custom表示は自身の木を構築するためである。`DropdownItem` にはnativeの項目がなく、複数の `Dropdown` で共有できる。
- **単一の値の所属（Issue #326）:** `MenuBarItem.submenu` と、`Window`・`ApplicationMenu` の `menu_bar` は、値を1つだけ持つ枠 `OwnedSlot` に保存する。枠は目印の `Rc<()>` を持ち、`Menu` と `MenuBar` は、自身が入っている枠の目印への `Weak` を `ParentLease<()>` として持つ。目印は枠とともに破棄されるため、所有者の型が `Window` でも `ApplicationMenu` でも同じ仕組みで貸し出しが解ける。設定の順序は、同じ値なら終了、確認、取得、保存、peerへの送信、前の値の解放である。送信の途中で再入した設定が前の値を戻していれば、解放しない。送信は枠を借用せずに行う。
  - `Window::close` は、native windowを閉じる前に `menu_bar` を外す。生成されたcomponentを経由しない、nativeの操作だけによるcloseでは、backendのregistryが所有者を手放す直前に `Window::__native_closed` を呼んで外す。`Window` と `MenuBarItem` の破棄では、peerがnativeの親から外す。破棄と閉じたwindowの片付けでは、WinUI 3の構造操作の失敗を無視する（`Drop` の中のpanicはprocessを止めるため）。
  - `Window` は閉じたことを記録し、以後の `menu_bar` の設定を無視する。
- **`ApplicationMenu`（Issue #326）:** `TrayIcon` と同じく、`UIElement` でないCore所有のhostである。`ApplicationMenuPeer` は `show`、`hide`、`close`、`set_menu_bar`、`dispose` と、menu barを表示するかを返す `presents_menu_bar` を持つ。`presents_menu_bar` が `false` のbackend（WinUI 3）には `menu_bar` を送らず、`MenuBar` も実体化しない。表示中の所有者は、backendの `crate::app` のregistryが、最初の `show()` から `close()` まで保持する。このregistryは自動終了の判定に使わない。`application::exit()` は、`TrayIcon`、`Window`、`ApplicationMenu` を、残りがなくなるまで繰り返し閉じる。`close()` がcall stack上で実行中の所有者は残し、`EXIT_DEFERRED` を立てる。その所有者がregistryから外れたときに `exit()` をもう一度実行し、間に表示されたものも閉じてからloopを終了する。`Window` の実行中の `close()` は、生成された `close()` がunmountの前から最後まで持つ `Window::__begin_close` で示す。
- WinUI 3のmenuの構造操作（`Items()`、`MenuFlyoutItemBase` へのcast、`Append`、`IndexOf`、`RemoveAt`）は、無視せず、操作名を示して直ちに失敗する。最善努力の装飾（アイコン、accelerator、文字）は、黙ったfallbackを保つ。
- 各backendのpeerは、自身のcallback registryの項目を所有し（WinUI3は `UiCallbackRegistryOwner`）、§7bと同じく、枠を借用せずに保存したcallbackを呼ぶ（`invoke_slot`）。
- これらの型の汎用の公開プロパティ（`enabled`、`selected_index` など）は、変更なしで§5に従う。

## 9. macro、コンストラクタABI、移行の順序

- Coreのcontrolは、引数のない `construct()` を持つ、既存のclass-backedの `#[component] struct` + `#[component] impl` を使う。このため、コンストラクタABI `__elwindui_ctor_<Name>` は、`__elwindui_props_<Name>` とともに `elwindui-core` がexportする。props macroとABIが同じ宣言classに属するため、`abi_props` は不要になる。
- view rootがnative組み込みcontrolである生成componentは、`into_any_view(self: Rc<Self>) -> elwindui::backend::AnyView` を保つ。Core所有のcontrolは `AnyView` を名指しできない。そのため、各backendは `Rc<T: NativeControlExt>` に実装した `#[doc(hidden)] trait __IntoAnyView` をexportし、生成されたmethodがそれをscopeに入れる。固有の `into_any_view` method（未移行のcontrol、生成component）は、引き続きmethodの解決で優先される。
- `elwindui::ui::Button` は、codegenで引き続き**Builtin**のpathとして解決する（`dsl_type_origin`）。修飾されたpath、Cargoで名前を変えたfacade、同じcrate・crateをまたぐ継承、必須入力の転送、多段、rust-analyzerのshadowは、引き続きPR #312のclass-backedのregistry（`register_class_backed_constructor`）を使う。変わるのは、宣言するcrateがbackendからCoreになることだけである。
- 削除の順序（PRごとに1段階。すべての段階で、完全な検証を通る状態を保つ）:
  1. peerの基盤 + `NativeControl` + `Button`（WinUI3、非対応のGTK4のfactory、testsupportのmockのfactory、Coreから得るfacadeのコンストラクタ。AppKitのソースはここで更新し、後で#316で検証する。D5）。
  2. `Window`。
  3. `CheckBox`、`RadioButton`、`Slider`、`ToggleSwitch`、`TextBox`、`TextArea`、`PasswordBox`。
  4. `Dropdown`(+`Item`)、`Menu`/`MenuBar`/`MenuItem`/`MenuBarItem`、`ScrollView`、`TabView`(+`Item`)。
  5. `#[component]` と `#[class]` の解析と展開から、`trait_only`/`struct_only`/`abi_props`（と、`struct_only` だけに適用された `no_ancestor_forward`）を、それらを支えたclass interfaceの橋渡しとskipの入口とともに取り除く。取り除いたmodeを使うと、modeの名前を示し、この設計を案内するコンパイルエラーになる。橋渡しのfixture、crateをまたぐテスト（現在は `class_chain_cross_crate.rs`）、`testsupport.rs` は通常のclassの連鎖になり、否定的なtrybuildのケースが、取り除いたすべてのmodeを対象とする（`tests/ui/removed_class_modes.rs`）。完了済み。`struct_only` だけが表現できた、連鎖の途中の汎用classは、もう対応しない。
- 互換性: `elwindui::ui::*`、`view!`、`new!`、`#[component(inherits ..)]`、`#[overrides]` だけを使う利用者のコードは、引き続きコンパイルできる。backendの具象型（`elwindui::backend::Button`）を名指しするコードや、自身で `trait_only`/`struct_only` のclassを書いたコードは壊れる。これは受け入れ済みであり、仕様の移行の注記に記録する。

## 10. テストの方針

- **mockのfactoryを使うCoreの単体テスト**（peerのmethodごとのcounter）:
  - mount・unmount・再mount・表示・非表示・layoutを通じて、Componentごとに `create_*` は1回
  - 送信の順序全体（基底の `background`/`tooltip` → controlのProp → callback）と値
  - 拒否された送信（`false`、次に `true`）は、後の計測で再試行し、その後止まる
  - 双方向の折り返しの抑止
  - nativeのactivationごとに、routed eventは1つ
  - Drop → `dispose()` は1回、`Weak` は強くできず、古いcallbackは、利用者のoverrideの有無にかかわらず何もしない
  - handlerが最後の所有者を解放するnativeのcallbackは、最後まで動き、その後1回だけ破棄する
  - peerの呼び出しの中からの同期的な再入（§6の「最後の書き込みが優先」）: 古い背景の結果が新しい拒否を隠さず、再入したtext styleの変更が `RefCell` のpanicなしに収束し、accessibilityのlabelと `disabled` が最新の論理値に従う
  - factoryなし、違うthread、非対応のcontrolに対する `#[should_panic(expected = ..)]`
  - backendの `init()` が失敗すると、factoryが登録されないままになる（差し替え可能なbootstrapの結果を使う、backendのテスト）
- **backendの記録の管理:** `is_default` を100回以上切り替えても、UI callback registryと所有者の登録が、元の数に定数を加えた範囲に収まる、WinUI3のhostされたテスト。
- **Window:** mockの `WindowPeer` が、最初の表示での保持、非表示・再表示の状態、取り消されたnativeのclose、再入するclose、受理されたcloseの解放、popupの破棄の順序を対象とする。
- **構築・継承の回帰:** 既存の `class_backed_component.rs`、crateをまたぐfixture、`new!`/`view!`/template、Cargoの別名、多段、生成→手書き→生成、`#[overridable]`。
- **削除:** 取り除いた各modeのtrybuildのコンパイル失敗のケース（`crates/elwindui/tests/ui/`）。
- **nativeの実機:** `docs/agents/testing.md` の実機の規則に従う、WindowsでのWinUI3のE2Eが、#313に必要である。AppKitのコンパイルとmacOSの実機のE2E（自身のButtonを解放するclick handlerを含む）は、#316の受け入れ条件である（D5）。#313は、それらを合格とせず `DEFERRED → #316` と記録する。

## 11. 採用しなかった代替案

- **構築時にpeerを早期に作る:** すべてのCoreの単体テストと、`init()` より前のあらゆる構築にfactoryが必要になり、mountされないcontrolのnative資源も保持することになる。
- **プロパティキーによる対応付け（`set_property(PropId, Value)`）:** 型エラーが実行時に移り、`#[prop]` のschemaと重複する動的な値のenumが必要になる。
- **Resultを返す実体化:** 実体化は、エラーの経路を持たないmount・計測の中で起きる。それらの経路に `Result` を通すと、プログラミングの誤りのために多くのシグネチャが変わる。
- **`cfg` で分けた、OSごとのCoreの実装:** #313が明示的に禁止している。backendの型をCoreに再び持ち込むことにもなる。
