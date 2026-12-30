# native controlの設計

関連仕様: [`../../specs/ui_spec.md`](../../specs/ui_spec.md)。

## 境界

`NativeControl` は、末端の表示をOSのwidgetが所有するElwindUIの要素を表す。共通コードは、公開プロパティ、論理的な関係、イベントを所有する。backendのコードは、widgetの作成、プロパティの変換、nativeイベントのtarget、破棄を所有する。

各native組み込みcontrolは、Coreの単一の具象Componentと、登録済みのfactoryを通じて作る、backendが実装するpeerからなる（Issue #313）。peerのcontract、実体化のlifecycle、失敗の境界は、[`native_peer_design.md`](native_peer_design.md) を参照。

backendの階層は `native_ui -> inner -> host -> render -> ffi` のままである。公開のUI moduleは、AppKit、WinUI、WinRT、Objective-Cの型を公開しない。

## hostと所有者の対応付け

hostは、各native widgetを、ちょうど1つのElwindUIの所有者に対応付ける。clip、スクロール、content rootに使うhelperのviewは、backendの実装上のノードであり、所有を公開controlへ転送する。

`ScrollView` は、nativeのスクロールhost、ElwindUIのcontent root、公開contentの部分木を使う。これにより、nativeのviewportの仕組みを公開のcontentモデルから分離し、独立したlayout・描画の境界を提供する。

## 差分反映

nativeの子は、活性なvisual treeから差分を反映する。安定したcontrolは、通常のプロパティ更新とhostの非活性化をまたいで、widgetのhandleを保持する。取り除かれたcontrolは、targetと購読を切り離し、handleを解放する。

プロパティの同期は、直接のプロパティでは送信型であり、継承するThemeやtextの値を解決する必要がある場合は、取得型またはrevisionに基づく。各プロパティには、正となる同期の経路が1つある。

## イベントとlayout

nativeのcallbackは、backendに依存しないイベントへ変換し、入力routerを通じて配送する。nativeの自然サイズは共通の計測パスに参加し、arrangeは、公開のlayout contractを再定義せずに、最終的なboundsを適用する。

control templateと、完全に自前描画のcontrolは、引き続き共通runtimeの関心事である。native widgetを選ぶのは、公開controlのcontractが、意図してOSの挙動に対応付ける場合だけである。
