# Animation と transition の仕様

本書は、ElwindUI の animation と transition の挙動を定める規範的な公開contractである。特定のbackendに依存しない内容だけを述べる。backendの文書は、フレームの供給と投影だけを扱う。

## 公開API

`elwindui_core::ui` とファサードの `elwindui::ui` は次を公開する。

```rust
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Animation {
    Linear { duration: Duration },
    EaseIn { duration: Duration },
    EaseOut { duration: Duration },
    EaseInOut { duration: Duration },
    Spring { response: Duration, damping_ratio: f32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transaction {
    pub animation: Option<Animation>,
    pub disables_animations: bool,
}

pub fn with_transaction<R>(transaction: Transaction, body: impl FnOnce() -> R) -> R;
pub fn with_animation<R>(animation: Animation, body: impl FnOnce() -> R) -> R;
```

`linear`、`ease_in`、`ease_out`、`ease_in_out`、`spring` は簡易コンストラクタである。durationまたはresponseが0の場合は即時に完了する。springのdampingは有限かつ正でなければならず、不正な値はプログラマのエラーとしてpanicする。カーブは単調増加する経過時間を使い、初期値・速度・サンプル時刻が同じなら結果は決定的である。

共通のvisual型は次のとおり。

```rust
pub struct VisualTransform {
    pub translation: Vector,
    pub scale: f32,
    pub rotation: f32, // radians
}

pub struct UnitPoint { pub x: f32, pub y: f32 }
```

`UnitPoint::new` は有限の値を受け付け、`0..=1` の範囲外も許す。`CENTER` と、辺・角を表す定数を提供する。v1のscaleは縦横均一で、負の値は取れない。translationとrotationは有限でなければならない。

## target値とpresentation値

アプリケーションの状態と公開プロパティのgetterは、常にtarget値を返す。animationがアプリケーションの状態をフレームごとに書き換えることはない。Measure、Arrange、Render、hit testing、nativeへの投影は、アニメーション可能な共通プロパティについてpresentation値を使う。実行中のanimationがなければ、presentation値は同期的にtarget値へ一致する。hostに載っていない要素はフレームを予約できないため、これも同期的に一致する。初回のmountが暗黙にanimationすることはない。

共通visualプロパティの既定値は、`opacity = 1.0`、恒等の `visual_transform`、`transform_origin` が `UnitPoint::CENTER` である。v1でアニメーション可能なlayoutプロパティは `margin`、`width`、`height`、`min_width`、`min_height`、`max_width`、`max_height` である。

`Visible` は通常どおり参加する。`Collapsed` はlayout、描画、入力のいずれにも参加しない。opacityが0の要素は透明だが、他の条件で有効ならhit testの対象のままである。`hit_test_visible = false` は入力だけに影響する。

transform originは、ローカル座標で `T(pivot) * R(rotation) * S(scale) * T(-pivot) * T(translation)` と合成する。ここで `pivot = (width * origin.x, height * origin.y)` である。

## 暗黙的animationのDSL

この修飾は通常のプロパティではない。

```rust
#[animation(
    animation = Animation::ease_in_out(Duration::from_millis(250)),
    value = expanded
)]
Button { width: if expanded { 280.0 } else { 140.0 } }
```

`animation` はanimationの式を受け取り、`value` は認められた種類の裸のtriggerフィールドだけを受け取る。初回のmountでは発火しない。スコープ付きtransactionは、依存する式・動的領域だけに適用され、無関係な兄弟はanimationしない。スコープが入れ子の場合は、最も内側の有効なスコープを使う。動的領域はtransactionを引き継ぎ、更新が重複することはない。v1には、利用者が定義したプロパティを汎用的にanimationさせるmetadataはない。

## Transition

公開するtransitionの値は `identity`、`opacity`、`scale(f32)`、`offset(Vector)`、`combined(self, other)`、`asymmetric(insertion, removal)` である。combinedのtransformはbaseのtransformと同じ方法で合成し、opacityの寄与は乗算する。

`#[transition(...)]` は、visualな `UIElementCollection` をhostとする `if`、`match`、`for` の動的領域が構造的に所有する、リテラルの `UIElement` の子にだけ書ける。静的な子、menuなどvisualでないcollection、その他のUIElementでないリスト要素には拒否される。検証は具体的なcontrol名ではなく、解決したcontentの能力に基づく。

transitionの上乗せpresentationは、baseのpresentationとは別に持つ。

```text
effective opacity   = base opacity * transition opacity
effective transform = base transform composed with transition transform
```

transitionの時間は、有効なtransactionから決まる。挿入時、子はmountされ、logicalとVisualの所有に加わり、insertion効果の状態で初期化され、入力を受け付けるようになり、identityへ向けてanimationする。有効なanimationがなければ、直ちにidentityの状態で挿入される。

animationを伴う削除では、logicalの所有は直ちに外れ、子は `Exiting` としてVisual collectionに残る。以降の入力が処理される前に、pointer captureを取り消し、focusを解除し、ショートカットとnativeの入力を抑止する。退場中のVisualは、上乗せpresentationがremoval効果に達するまで描画され、その後ちょうど1回だけ取り除かれてunmountされる。退場中は、layout、hit testing、focusの移動、ショートカットに参加しない。

退場中の子は、元のVisualのz位置に留まる。同じlogical位置に挿入された代わりの子は、退場するVisualの後ろに並ぶため、通常の描画順で最前面になる。以前の子が動的slotを離れた後に再び現れる場合は、新しい子を作る。退場中の古い子を復活させることはない。ownerの破棄は即時であり、退場transitionを再生しない。

<a id="layout-reflow"></a>
## レイアウトのreflow（Layout reflow）

構造の変更とは、layoutに参加する子が変わることである。Visualの子の追加、挿入、削除、並べ替え、退場transitionの開始、`visibility` の `Visible` と `Collapsed` の切り替えが当たる。layoutは常に、変更後の目標の構造を直ちに解決する。退場中の子のために場所を残すことも、途中の構造でlayoutを解くこともない。

この変更をanimation付きのtransactionの中で行うと、layoutの直接の結果として親の中での配置位置が変わった*既存の* ActiveかつVisibleな要素は、最後に描画された位置から新しい目標位置へ、位置（x/y）だけをanimationする。無関係な兄弟はanimationしないという暗黙的スコープの規則は、プロパティの変更についての規則である。スコープ内で行った構造の変更がlayoutに及ぼす結果は除外しない。構造の変更によるサイズの変化は、直ちに目標値になる。`width`、`height`、`margin`、min/maxの明示的なプロパティanimationは、これまでどおり通常のlayoutを通じて兄弟を動かし、追加のreflowを始めない。

次のものはreflowしない: 新しく挿入された、または新しく表示された要素（自身の挿入transitionがあれば、それだけを使う）、退場中の要素（削除transitionの下で、最後の位置に描画され続ける）、collapsedの要素、host木の初回mount。親が動いた要素が、親の移動量の分だけさらにreflowすることはない。

reflowは、要素自身のbaseとtransitionのtransformより前に、親のlayout軸で適用するpresentationの平行移動である。

```text
T(arranged offset) * T(layout reflow) * local_transform(base composed with transition)
```

公開getter、layoutへの参加、アプリケーションの状態はtarget値のままである。描画、hit testing、クリッピング、nativeへの投影、accessibilityのboundsは同じ合成済みpresentationを使うため、移動中のActiveな要素は見えている位置で入力を受け取る。退場中の要素は操作できないままである。

目標の変更は連続的に行う。要素がすでにreflowの平行移動 `D` を示しており、新しい構造の変更で目標が `L_old` から `L_new` に動いた場合、新しい平行移動は `D + (L_old - L_new)` から始まる。このため見える位置は飛ばず、springは現在の速度を保つ。animation付きtransactionの外での構造の変更、`disables_animations`、durationが0、または `reduce_motion = true` の場合は、動いた要素を直ちに目標位置に置き、reflowを取り消す。reflowの途中で `reduce_motion` を有効にすると、直ちに目標位置になり、以降のreflowフレームは予約されない。有限でない座標はanimationせず、直ちに目標位置になる。次のlayoutまでに構造の変更が複数回起きた場合、animationするかどうかは最後の変更が決め、始点は最後に描画された位置である。

## 入力、クリッピング、reduced motion

hit testingは、描画されたpresentation transformと、有効なすべてのクリッピング祖先に従う。回転したクリップを軸平行の矩形で近似することはない。特異なtransformを持つ部分木はhit testの対象外になる。opacityが0でも対象外にはならない。退場中のVisualは決してhit testの対象にならない。

`Environment` のキー `reduce_motion = true` は、共通のanimationとtransitionを直ちに完了させ、フレームを予約しない。このキーは、プラットフォームのaccessibility設定との自動連携を意味しない。

## backendの保証とv1の範囲

カーブとlifecycleの意味は、どのbackendでも同じである。backendがフレームを供給する方法は [`animation_design.md`](../design/runtime/animation_design.md) で述べる。native controlは、自前描画と同じtransform・opacityの挙動を示さなければならず、退場中に操作可能なままであってはならない。

キーフレーム・フェーズanimation、利用者定義プロパティの汎用animation、縦横不均一・skewのtransform、Brush・Gradientの補間は、明示的に対象外とする。
