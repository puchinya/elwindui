# Accessibility runtime の設計

関連仕様: [`../../specs/accessibility_spec.md`](../../specs/accessibility_spec.md)。

## 所有と木の分離

意味的なaccessibilityは `elwindui-core` が所有する。hostに載った `UIElement` の木は、保持した `RenderTree` やbackendのnativeの子とは独立に走査する。`AccessibilityId` は、Coreの構築時にプロセス全体のatomicなcounterから割り当て、`render_group_id` から導出することはない。nativeのAppKit・XAMLのオブジェクトは投影であり、Coreの公開APIを越えない。

runtimeはglobalではなく、hostごとに持つ。

```text
hosted Core root
  -> AccessibilityRuntime
       -> immutable AccessibilitySnapshot
       -> AccessibilityId -> Weak<dyn UIElementExt>
       -> revision / effective diff
  -> weak AccessibilityHost scheduling route
```

rootは、`RelayoutHost`、`FocusHost`、`CoordinateHost`、`PointerGestureHost` と並んで `AccessibilityHost` を受け取る。backendの実装は、自身のhostへのweakな経路だけを持つ。rootのクリアまたはunmountは、すべての能力を解除して循環を断つ。

## snapshotの構築

runtimeは、Coreのlayoutが配置済みの形状を作った後、host rootから `visual_children()` を走査する。各訪問では、最初に `Visibility::Collapsed`、hostのactiveの状態、`Exiting`、`accessibility_hidden` を確認する。透過ノードは子へ再帰し、意味を持つ子孫を引き上げる。有効な組み込みroleまたは明示的なroleがあれば、snapshotのノードを作る。子孫を出力するかどうかは `Automatic`、`Ignore`、`Contain` で決まる。訪問済みの `AccessibilityId` の集合により、表示の構造が同じCoreの要素に複数回到達しても、重複して出力しない。

boundsは、transform originを含めて、`arranged_offset()` と既存のローカルpresentation transformから累積する。transform・hit testのアフィン変換のhelperは、accessibility用に再実装せず、共有または整理して使う。変換後の矩形は、軸に平行なroot相対の `Rect` に正規化する。形状がない場合は空の矩形になる。スクリーン座標への変換は、引き続きbackendの責務である。

snapshotは、adapterからの読み取りに対して不変である。内部の平坦なindexがsnapshotのノードを指すことはあるが、公開のsnapshotは値と子のvectorだけを含む。アプリケーションやプラットフォームのcallbackを呼び出す間、runtimeの可変借用を保持することはない。

## 組み込みの意味とactionの流れ

Coreのcontrolは、通常のclassのoverrideの仕組みで、組み込みの意味とactionを提供する。組み込みcontrolは、既存の公開setter、routed event、クリックの経路、`focus()` を呼び、native handleを直接変更しない。明示的なUIElementのプロパティは、組み込みの既定値の後に統合する。roleは指定があれば明示値、テキスト・値のフィールドは設定されたときだけ上書き、子の挙動は指定された明示プロパティに従う。

adapterからの配送は、次の順序で行う。

1. runtimeの可変借用を保持せずに、`AccessibilityId` からweakなownerを解決する。
2. ownerがまだこのhostに接続され、現在のsnapshotに参加していることを確認する。
3. `perform_accessibility_action` を呼ぶ。
4. `false` が返った場合は、登録された `on_accessibility_action` のcallbackを取り出して呼び出す。
5. actionの後に、意味の更新を要求し、まとめる。

callbackは、runtimeの借用をすべて解放した後に呼び出す。callbackは、自身を取り除くこと、子を作り直すこと、focusを変えること、値を更新することができる。ownerがない、hostが一致しない、現在の意味ノードがない場合は `false` を返し、fallbackとしてnativeの子を呼び出すことはできない。

## invalidationと有効な変化

accessibilityのsetterは、そのプロパティが必要とするlayoutのinvalidationに加えて、意味のinvalidationを要求する。組み込みの値・状態の変化は、通常のCoreの変更と同じ通知経路を使う。focusの遷移は、既存のfocus trackerが `focus_state` を更新した後に更新を要求する。子collectionの変更、活性化・非活性化、表示状態の変化、`begin_exit` は、直ちに更新を要求する。

hostは、イベントループの1回の中で繰り返された要求をまとめてよい。新しいsnapshotを公開する前に、順序、bounds、focus、値、actionを含む、有効なノードの構造と意味フィールドを比較する。backendの通知は補助的なものであり、構造、focus、値が実際に変化したときだけ送る。正しい値は、常に現在のsnapshotの問い合わせから得る。

## templateと参加

意味の走査はCoreのvisual treeを使うが、templateの所有の境界を認識する。templateを持つ `Control` は、組み込みまたは明示的なroleで意味を持つ場合、公開の意味ノードを1つ持つ。templateの非公開の装飾は、`Automatic` では独立して公開しない。`ContentPresenter` は、論理contentを視覚的に配置するが、contentの第2の意味ノードは作らない。透過的なlayout・表示用の要素は子孫を引き上げる。`Ignore` と `Contain` は、有効な現在の意味ノードだけに適用する。

`VisualParticipation::Exiting` は、描画の走査がtransitionの完了まで保持していても除外する。これにより、意味は直ちに取り除き、視覚の後始末は先送りする。通常のcollectionからの削除とhostの非活性化は、次または現在のruntimeの状態からownerを消す。古いadapterオブジェクトは安全なままだが、問い合わせはできない。

## 要素ではない項目の意味

nativeの `TabView` のtab（`TabViewItem`）は `UIElement` ではなく、visual treeに現れない。このような項目の意味ノードは、所有する要素がCore内部のhook `__accessibility_owned_nodes` で提供する。各ノードは、項目が保持する安定した `AccessibilityId`、意味、ownerのローカル座標での矩形を持つ。runtimeは、それらをownerの意味的な子の先頭に置き、ownerと同じtransformでroot座標へ変換する。ownerの子の挙動が `Ignore` なら出力せず、ownerが無効ならノードも無効にする。

actionは、ownerの参加状態と、ownerが今もそのノードを提供し、そのactionを公開していることを確かめてから、`__perform_owned_accessibility_action` へ渡す。利用者のcallbackへのfallbackはない。

`TabView` は、見出しの矩形を `TabViewPeer::tab_header_bounds` から得る。AppKitは、`NSTabView` が見出しの描画に使う `NSSegmentedControl` の各segmentのAXの矩形を使う。それがないシステムでは、公開APIの `tabViewItemAtPoint:` で範囲を探す（macOS 26では、収まらずに短縮された見出しについて、この問い合わせが描画と異なる位置を返すため、第1の手段にはしない）。全tabの矩形がsegmentから得られたときだけ、大きさ・見出し・リストが変わるまで結果を保持する。AppKitのlayoutを動かす間は、保持先を借用しない。WinUI 3は、XAMLの `TabViewItem` の配置から求め、見出し列のスクロール領域（`ScrollContentPresenter`）に見えている部分に切り詰める。領域の外にあるtabは矩形を持たない。XAMLはCoreのlayoutより後に見出しを配置することがあるため、`LayoutUpdated` で矩形が変わったときだけpeerがCoreへ知らせ、Coreが意味の更新を要求する。矩形が得られないtabは、空のboundsで公開する。

## 入れ子のhostの木

nativeの `TabView` のページやnativeの `ScrollView` のcontentは、自身の `AccessibilityRuntime` を持つ入れ子の `TreeHost` にある。所有するcontrolは、そのcontentの論理的な親であってvisualの親ではないため、所有側のhostの走査はそのcontrolで止まる。このため投影では、runtimeを統合せず、backendでの合成によって入れ子のhostを差し込む（各hostは自身のID、root相対のbounds、actionの配送を保つ）。

共通の固定位置の規則はCoreにある。再構築のたびに、訪問した各要素の行きがけ順の位置を記録する。`AccessibilityRuntime::hosted_anchor(owner)` は、ownerとそのvisualの祖先のうち最も近いsnapshotのノード（`None` = host root）と、そのノードの意味的な子のうちownerより前にあるものの数を返す。要素が提供したノードは、常に前にあるものとして数える。直前の再構築がownerを訪問していない場合、ownerが別のhostに属する場合、owner自身が `Ignore` のノードである場合は `None` を返す。

backendは、投影したノードの子を、意味的な子と入れ子のhostの順序付きの列として列挙する。activeで、公開済みの木を持ち、ownerがこのhostに固定位置を持つ入れ子のhostを、すべてその位置に差し込む。入れ子のrootは透過なので、代わりに自身の子（入れ子の中の入れ子のhostを含む）を列挙する。入れ子のhostの活性状態の変化、接続・退役、構造の更新は、ownerが固定位置を持つhostに構造変更の通知を要求する。入れ子のrootのpeer自体は、公開の木の一部ではないためである。popupのcontentのhostは、入れ子のhostの木ではない。

## AppKitの投影

`TreeHost` は、`AccessibilityId` をキーとする合成 `NSAccessibilityElement` のcacheを所有する。hostは、Coreのsnapshotを、安定した親、子、移動順序を持つ意味的な子として公開する。cacheした各オブジェクトは、問い合わせ時に、role、label、値、hint、identifier、有効・focusの状態、rootからスクリーンへ変換したframeをsnapshotから読む。hit testingは、snapshotのboundsを検索し、合成オブジェクトを返す。

actionは、IDでCoreのruntimeを呼ぶ。cacheは、有効なsnapshotの変化の後に整理し、hostの破棄の前にすべて消す。`NativeIslandView` は、transform、入力、nativeの格納の境界であり続けるが、合成hostが有効になると、ActiveとExitingのどちらの状態でも公開のaccessibilityの子を返さない。内側の生のnative controlが、重複した公開の子として現れることはない。

入れ子のhostの木は、Rustで差し込む。各 `TreeHost` は、自身を入れ子のcontentとして所有するcontrolをweakに記録する（nativeの `TabView` と `ScrollView` のpeerが設定する）。生存中のhostのthreadローカルなweak registryにより、所有側のhostは、ownerが自身に固定位置を持つactiveな入れ子のhostを見つける。投影したノードの `accessibilityChildren` は、意味的な子を列挙し、固定位置を持つ入れ子のhostのrootの子を（再帰的に）その添字に差し込む。入れ子のroot直下のノードは、所有側のhostでの固定位置のノード（またはそのhost自身のroot直下の親）を `accessibilityParent` として報告する。`accessibilityHitTest:` は、所有側のsnapshotより先に、固定位置を持つ入れ子のhostを調べる。入れ子のhostのsnapshotまたはownerの変化は、ownerが固定位置を持つhostに `NSAccessibilityLayoutChangedNotification` を送る。

## WinUI 3の投影とC++の境界

`TreeHost` の実際の背後の要素は、Canvas互換のC++/WinRTのXAML派生classである。その `OnCreateAutomationPeer` は、rootの `FrameworkElementAutomationPeer` の実装を返し、その `GetChildrenCore` は、狭いRust C ABIを通じてCoreのsnapshotだけを読む。仮想の意味的な子peerは、整数の `AccessibilityId` でcacheする。peerのidentityは、nativeの子のidentityに結び付かない。

C++が所有するのは、合成可能なhostの派生、AutomationPeer・patternの配線、値のコピー、callback contextの寿命だけである。roleの選択、Core要素の走査、意味の方針の保持、IDの所有、controlの変更、利用者のcallbackの直接の呼び出しは行わない。Rustが、runtime、走査、意味の値、配送を所有する。`Rc`、Rustの参照、nativeのポインタ、借用した文字列がABIを越えることはない。値は、呼び出し側が所有するbufferまたはstructへコピーする。

入れ子のhostの木は、同じ列挙で差し込む。Rustは、ノードの子を意味IDと入れ子のbridgeのキー（`child_id` / `child_bridge`）として列挙する。rootと仮想peerが共有するC++のhelperは、入れ子のbridgeのrootの子をその場所に追加し、列挙しているpeerを親とし、深さのguardを設ける。差し込んだpeerは、自身のbridgeにcacheされ、そこから記録を読む。各仮想peerは、現在の親に対する相対の記録を返すので、boundsは正しく合成される。nativeの `TabView`/`ScrollView` のXAML peerは `Raw` のままである。

bridgeは、XAMLのhostの破棄より前にcallback contextを切り離す。遅れて届いたUIAの呼び出しは、空または利用不可の値を返す。UIの変更は、WinUIのUI threadに予約する。nativeの投影の子には、必要最小限のXAMLのaccessibility viewの抑止を適用し、独自のhost peerを公開の木にする。HWND全体に対する生の `WM_GETOBJECT` providerは導入しない。

rootは、名前、control type、bounds、有効状態、focus、子、focusのactionを公開する。Rustは、Coreのrole、状態、値・範囲のデータ、実行可能なactionの集合から、コピーした `patterns_mask` を導出する。cacheした内部の `SemanticPeer` は、`IInvokeProvider`、`IToggleProvider`、`IRangeValueProvider`、`IValueProvider`、`ISelectionItemProvider`、`IExpandCollapseProvider` を直接実装する。`GetPatternCore` は現在の記録を読み直し、対応するbitがあるときだけproviderを返す。このため、Invoke、Toggle、RangeValue、Value、SelectionItem、ExpandCollapseは、nativeのXAML peerへのfallbackなしに、Coreの条件に従う。secureなテキストがValue providerを公開することはない。RadioButtonのSelectionContainerは、Coreのcontractがgroup・コンテナの意味を提供するまで、意図的にnullとする。

AutomationIdは、Coreのidentifierからコピーする。意味のboundsは、XAMLのcontent islandの `ContentCoordinateConverter` を通じて、Canvas・rootの座標からデスクトップの物理スクリーンピクセルへ変換する。変換に失敗すると空の矩形になる。合成したrootのpeerは、Canvasが内部のどこにあるか（MenuBarの下、windowedなPopupの中）ではなく、XAMLのcontent rootの物理的な原点を自身のframeとして報告する。WinUIは、親相対の仮想peerの矩形をそのcontentの原点に対して合成するためである。これにより、入れ子のhostから差し込んだpeerを含むすべての仮想の子孫が、実際のスクリーン位置を報告する。入力とpopupの配置が使う論理DIPへの変換は、同じ物理座標のhelperの上に重ねる。UIAのFocusはCoreのFocusを呼び出し、action後のプロパティは、新しいsnapshotの問い合わせから得る。

## 破棄と失敗時の挙動

hostの破棄は、プラットフォームのcallbackの切り離し、AX・peerのcacheのクリア、Coreのhostの能力の解除、runtimeのsnapshotとowner対応表の解放、nativeのhostの解放、の順で行う。backendのadapterのエラーは、layout、描画、入力から隔離する。adapterは空または利用不可の投影を公開してよいが、投影の失敗を隠すためにnative widgetから意味を再構築することはない。

## テストの方針

Coreのテストは、IDの安定性、透過ノードの走査、明示的なCanvasの意味、非表示・collapsed・inactive・退場中の除外、Ignore/Contain、templateとcontentの重複排除、並べ替え、secureなテキスト、再入による削除、組み込みactionの経路を対象とする。AppKitのテストは、cacheのidentity、対応付け、順序、action・古いIDの配送、破棄、nativeの重複の抑止を対象とする。WinUIのテストは、Windowsで、独自peerの作成、snapshotだけから得る子、cacheのidentity、patternの条件、nativeの重複の抑止、ABIの破棄を対象とする。`tests/e2e/` 以下のbackendに依存しない恒久的なシナリオ1つを、プラットフォームごとのAppKitとWinUIのdriverが使う。
