# 描画の設計

関連仕様: [`../../specs/graphics_spec.md`](../../specs/graphics_spec.md)、[`../../specs/ui_spec.md`](../../specs/ui_spec.md)。

## 保持モデル

活性な各要素は、自身のローカルのcommandと子のgroupを含む `RenderGroup` を構築する。`RenderTree` は、前回のgroupの階層を保持し、次の階層との差分を反映する。これにより、変わっていないbackendの資源を再利用できる。

`RenderContext`、`RenderCommand`、`RenderGroup`、`RenderTree` は、graphicsのcontractが説明する、backend拡張のための公開の記録の接合面を形成する。具体的な差分反映のアルゴリズム、再生の資源graph、cacheの方針は、内部の構造のままである。

## 差分反映

ノードのidentityは、UI treeのidentityに従う。差分反映は、変わったgroupを更新し、新しいgroupを作り、なくなった、または不活性になったgroupを取り除く。取り除くときは、そのノードに関連するbackendのcacheを刈り取る。cacheが、所有する描画ノードより無期限に長く残ってはならない。

groupのcommandを記録し直すと、その永続的な `generation` を加算する。`is_dirty` は、一時的なスケジュールの信号にすぎない。backendの末端の差分検出は、`CommandFingerprint` を使って、異なる形状や塗りを安価に除外してよい。ただし、native資源を再利用する前に、`RenderCommand::visually_eq` で等しいことを確認する。

clip、transform、opacityは、決定的な親から子へのstackで適用する。backendの再生は、groupの後に状態を復元しなければならず、兄弟のgroupが一時的な状態を引き継ぐことはない。

## backendの接合面

共通runtimeは、保持するgroupとinvalidationの信号を生成する。AppKitは、それらをCore Graphics・layerの資源へ再生し、WinUI 3は、Win2D・Compositionの資源へ再生する。それらの対応付けと生存期間の詳細は、backendの文書が定める。

画像とvectorのcacheのキーは、安定した資源のidentityと、raster結果に影響する描画パラメータである。自動のrasterサイズは、需要が下がった後に縮小してよい。刈り取りは、全体での経過時間だけではなく、木の所有に基づいて行う。

## 活性化

hostの部分木を非活性化すると、その `RenderTree` とbackendの描画cacheを捨てるが、UI treeとnative controlの状態は保持する。再活性化は、現在のviewportでのlayoutの後に、新しい木を作る。
