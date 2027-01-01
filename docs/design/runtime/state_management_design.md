# 状態管理の設計

関連仕様: [`../../specs/dsl_spec.md`](../../specs/dsl_spec.md)。

## componentの状態

component macroは、構築の引数、可変のプロパティ、privateな状態、計算値、バインド可能なViewModelの参照を区別する。生成した依存の追跡は、変わったフィールドに依存する式と動的領域だけをrefreshする。

状態の変更は、公開の型が明示的に同期を提供しない限り、UI threadに限る。生成した通知は、任意のthreadからbackendのコードを呼ぶのではなく、UIの同期を予約する。

## 計算値の更新順序

生成器は、変更されうるフィールドごとに、それに直接・間接に依存する `#[computed]` を依存順に並べた一覧を作る（`codegen.rs` の `ComputedDependents`）。viewmodel・store・componentのすべてのsetterがこの一覧を使う。setterは、値を書き込み、一覧のすべてを1回ずつ再計算し、その後に通知する。したがって、購読者が更新途中の計算値を読むことはない。`#[async_computed]` は同期の連鎖の終端であり、同期の再計算がすべて終わった後にspawnする。そのfutureが完了すると、`#[async_computed]` 自身を起点として同じ手順（書き込み、再計算、通知）を行う。捨てられた古い結果は、何も更新しない。

`#[environment]` のフィールドも起点になる。componentの構築時にはmount先のEnvironmentがまだないため、算出値の初期値はKeyの既定値から仮に計算し、mount時に実際の値を解決した直後、子を構築する前に再計算する。その後の変更は、Environmentの購読が同じ順序で反映する。`#[prop]` などの初期値は後から補正されないので、そこからEnvironmentのフィールドは参照できない。

最初の値も、宣言の順ではなく依存順に計算する。互いに読み合う `#[computed]` はコンパイルエラーにする（Issue #468）。

`#[overrides] #[computed]` は、祖先の格納先・getter・通知を使い、計算の式だけを仮想メソッドで差し替える。派生側の式だけが読むフィールドの変更は、派生側のsetterが祖先の再計算を呼ぶ（Issue #468）。

依存の収集と、参照からaccessorへの書き換えは、同じ1つの走査（`FieldRefRewriter`）が行う。actionの本体の書き換えも、この走査を使う。両者を分けると、書き換えたのに追跡しない参照や、その逆が生じる。

## 購読の解除

購読の解除は、ハンドラの一覧から自分の項目を取り出し、一覧の借用を終えてから項目を破棄する（`reactive::remove_handler`）。ハンドラは、同じownerへの別の購読を所有していることがある（itemを読む分岐を持つ`for`の行）。借用したまま破棄すると、内側の解除が一覧を借用できず、項目が残る（Issue #468）。

## ViewModelのバインディング

`#[bindable]` のフィールドは、ViewModelのidentityを保持し、プロパティの変更通知を購読する。OneWayとTwoWayのバインディングは、生成した読み取りの経路を共有する。TwoWayは、DSL仕様が定める、targetからsourceへのイベントの経路も設置する。

ViewModelを置き換えると、新しいものに接続する前に、古い購読を切り離す。動的な `if` / `match` / `for` の領域は、最新のsourceのsnapshotから差分を反映し、DSLのcontractが与える場合は、項目の安定したidentityを維持する。

## 非同期処理（Async work）

`spawn_local` は、UI threadに結び付いたfutureのための、runtimeの接合面である。backendのapplication loopが、task executorを設置し、UI threadで起こす。完了は、通常の通知の経路を通じて、component・ViewModelの状態を更新する。

長時間実行する、またはblockする処理は、UI threadの外で実行し、結果をこの接合面へ返さなければならない。cancelは、所有者のlifecycleに属する。unmountしたcomponentが、未完了のtaskだけを理由にcallbackを保持してはならない。

`#[async_computed]` のフィールドは、依存が変わるたびに、`spawn_local` を通じて式を再び実行する。フィールドごとのgenerationのcounterを、各spawnの前に同期的に加算し、古い実行中の再計算を無効にする。現在のgenerationと一致しなくなった完了は、observerに通知せずに捨てる。これは真のcancelではなく、以前のfutureは最後まで実行される。また、unmountを契機とする汎用の後始末がruntimeに結線されていないため、component・ViewModelの破棄にはまだ及ばない。生存中の `Rc` は、いずれにしても、実行の間、再計算を保持し続ける。

`#[elwindui::main]` は、background非同期runtimeを自動で設置する。生成した `fn main()` は、`elwindui::init()` の直後、`elwindui::application::run(...)` の前に、`elwindui::core::task::install_background_runtime()` を呼び、返された `tokio::runtime::Runtime` を、`main` の残りの間、ローカルのバインディングで生かし続ける（`main` は、プロセスの終了時に `application::run` が戻るまで戻らない）。`elwindui::core::task::spawn_background` は、`'static + Send` のfutureをそのruntimeのthread poolへ渡し、`tokio::task::JoinHandle` を返す。`#[async_computed]` の式は、そのhandleを `.await` することで、実際にthreadの外で行うI/Oへ移り、その後、他のawaitしたfutureとまったく同じように、`spawn_local` のUI threadに結び付いたexecutorで再開する。`spawn_local`/`LocalExecutor` 自体は変わらず、I/Oを直接動かすことはない。UI threadに結び付いた再開だけを行う。`crates/elwindui-core/tests/spawn_local_cross_thread_wake.rs` は、このthreadをまたいで起こす経路を、本当に中断するfutureで検証する（以前のすべてのasync actionの例のように、最初のpollで完了するものではない）。

複数threadの `tokio` runtimeを無条件に動かすため、`#[async_computed]` のフィールドが1つもないものを含め、すべてのElwindUIアプリケーションがworker threadの起動コストを払う。これは、手動でruntimeを設定しなくても `#[async_computed]` が動くことを優先した、0.1.0で受け入れたトレードオフである。条件付き、または設定可能なruntimeは、将来の改訂に委ねる。

## store（Stores）

`store` は、`viewmodel` と同じフィールドの語彙（`#[observable]`、`#[computed]`、`#[async_computed]`、`impl` から検出するaction）を共有し、同じ通知モデルに乗る。プロパティ変更の配送を迂回することも、backend固有の状態を共通APIを通じて観察可能にすることも、してはならない。

`viewmodel` と違い、`store` を保持する単一のcomponentはない。プロセス全体のsingletonであり、最初のアクセスで遅延して構築し、`#[elwindui::theme]` がすでに使うのと同じ `EnvironmentContext` の仕組みを通じて設置する。`TypeName::instance()` は、通常のRustコードから、共有の `Rc<TypeName>` を返す。別のstore自身のフィールドの式からも、追加のDSLの結線なしに使える。`#[elwindui::store]` は `StoreInstance` も実装する。`view!` は、所有者のpath `TypeName::instance().field`（`docs/specs/dsl_spec.md` §3/§9）を通じてstoreを読む。そのloweringと購読は、[`../tools/observable_reference_design.md`](../tools/observable_reference_design.md) が説明する。
