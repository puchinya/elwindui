# Animation runtime の設計

本設計は、公開する意味をbackendに移すことなく [`animation_spec.md`](../../specs/animation_spec.md) を実現する。

## 状態と所有

アニメーション可能な共通プロパティは、それぞれtargetとpresentationの格納領域を持つ。setterはtargetを直ちに更新し、UI threadローカルの現在の `Transaction` を参照する。hostに載った要素は、targetとpresentationの組をhostごとの `AnimationRuntime` へ渡す。hostに載っていない要素は、直ちに一致させる。公開getterはtargetを読み、layout、retained描画、hit testing、nativeへの投影はpresentationを読む。

transactionのstackは、同期的なclosureの範囲に限られる。threadローカルで、RAII guardによってpanic時も安全であり、awaitの境界を越えることはない。入れ子のtransactionは `disables_animations` を継承し、内側のanimationが継承した無効化フラグを解除することはできない。

## AnimationRuntime

`AnimationRuntime` は、hostに載った1つの木に属する。実行中のchannelの状態、単調増加する開始時刻とサンプル時刻、springの速度、transitionの上乗せ、保留中の最も強い `InvalidationKind` を所有する。hostへの経路は、weakまたは能力ベースである。フレームの要求はまとめて行い、channelがなくなると止まり、hostの非活性化・破棄のときに取り消す。テスト用のhostは、sleepせずに明示的な経過時間で進める。

目標の変更では、現在のpresentationをサンプルし、その値から新しい軌道を始める。springの目標の変更は、サンプルした速度を保つ。width/height/min/max/marginのchannelはMeasureのinvalidationを、opacityとtransformだけのchannelはRenderのinvalidationを要求する。まとめるときは最も強い種類を残す。

## transformと描画の流れ

ローカルのtransform originの合成はCoreの1つのhelperが所有し、すべての利用側がそれを使う。`RenderGroup` は、親のtransformを末端の命令に焼き込まず、presentationのtransformとopacityを保持する。このため、親のanimationが無関係な命令bufferを作り直すことはない。reconcileは、既存のpaintとnativeのZ順の扱いを保ったまま、presentationの変化を検出する。

hit testingは、累積したtransformを再帰的に渡し、子へ降りる前にローカルのclipを検査する。`AffineTransform::invert` を使い、逆変換に失敗したtransformの部分木は対象外とする。

## 動的な削除

`UIElementCollection` は、引き続きlogicalとVisualの所有の境界である。logicalの列挙とlayoutはactiveな子を使う。Visualの走査は、一時的に `Exiting` の子を含むことがある。削除は、logicalの動的な記録とその購読を破棄し、captureを取り消し、focusを解除し、`TransitionHost` を呼び出し、完了したときに初めてVisualを取り除いてunmountする。完了処理は冪等である。

参加の判定は共通のhelperに集約し、layout、描画、focus、ショートカット、hit testingの間でlifecycleの判定がずれることを防ぐ。

## レイアウトのreflow

layoutのreflowは、仕様が定める構造変更時の位置animationを、公開channelなしで実現する。`AnimationRuntime` は、channelのキーに非公開の `RuntimeChannel::{Public(AnimationChannel), LayoutReflow}` を使い、reflowは平行移動だけの `AnimatedValue::Transform` を使う。channelを挿入するたびにgenerationを割り当てるため、`tick` のcallbackの中で取り消し・置き換えされたchannelが再挿入されることはない。

意図は、変更が起きた時点で記録し、reconcileの間にtransactionから読むことはしない。hostは、closureが終わった後にlayoutを行うことがあるためである。有効なVisual collectionのadd/insert/remove/remove_at/clear、activeからexitingへの移行、`Visible <-> Collapsed` は、hostごとの保留中の意図 `Animate(Animation)` または `Snap` を記録し、最後のものが優先される。`Animate` には、正規化済みで有限かつ即時でないanimation、有効なtransaction、`reduce_motion = false` が必要である。何も変えない変更、退場の完了、部分木の破棄（`unmount_subtree`。`DynamicChildSlot::clear` とownerのunmountを含む）の間の変更は、何も記録しない。プロパティのsetterが意図を記録することはない。

`layout_root` は、Arrangeの後に保留中の意図を有効にする。有効になった後の最初の `RenderTree::reconcile` がそれを消費する。描画だけのパスと、最後のlayoutの後の変更は、意図を保留のままにする。`RenderTree::new` は意図を破棄するため、最初のmountやhostの作り直しがreflowすることはない。

以前の位置は、同じ安定した `render_group_id` に対応する、保持済みの `RenderGroup.offset` である。`arranged_offset` は、invalidationで消えることがあるため基準にならない。Activeでlayout済みの子について有限のoffsetが変わった場合、`Animate` は実行中のreflowをruntimeの現在時刻でサンプルし、`D_current + (old - new)` から始め、速度を保ち、0を目標にする。`Snap` はその要素のreflowを取り消して0を書き込む。意図のないパスは、実行中のreflowに触れない。

開始時の平行移動は、`UIElement::layout_reflow_translation` と反映済みのgroupのtransformへ同期的に書き込み、RenderTreeを借用している間に再入するinvalidationを起こさない。フレームの起動はreconcileの後に1回要求し、以降のtickはRenderのinvalidationを通じて公開する。完了すると0を書き込み、channelを取り除く。`reduce_motion` または破棄された要素を検出したtickは、channelを取り消して0を書き込む。Renderだけのパスは、それ自体では意味snapshotを作り直さない。このため、reflowを進めたtickは、既存の `request_accessibility_update` の経路で、木のaccessibilityの更新を1回要求する。

Coreの1つの合成関数 `effective_local_presentation_transform` が `T(layout_reflow_translation) * local_transform(base + transition)` を返す。描画の構築とreconcile、hit testing、accessibilityのboundsは、これを親の配置offsetの平行移動の内側で合成する。このため、nativeへの投影は、自前描画のcontentと同じ `RenderGroup.transform` を使う。animationのframe hostの登録を解除すると、保留中の意図と実行中のreflowを破棄し、平行移動を元に戻す。

## backendの能力

`AnimationFrameHost` は、hostごとのruntimeとフレームの起動要求を提供する。`TransitionHost` は、退場中のnative入力を同期的に抑止し、退場の資源を解放する。AppKitは既存のnative islandのコンテナを通じて投影し、CVDisplayLinkからmain threadのtickを届ける。WinUI 3は `CompositionTarget.Rendering` からXAMLの子のtransformとopacityへ投影し、idleになるとtokenを解除する。backendが失敗した場合は、安全な即時の後始末へ切り替える。

## 検証の方針

カーブ、transaction、transform、hit test、目標の変更、invalidation、collectionのlifecycleの純粋なテストはCoreで動かす。codegenのテストは、AST metadata、scopeごとの更新、入れ子のscope、triggerの検証、transitionの変換を対象とする。AppKitのテストは、islandへの投影、抑止、フレームのthread安全性を対象とする。WinUIのテストは、利用できる場合にWindowsでコンパイル・実行する。macOSの結果をWinUIの検証とすることはできない。
