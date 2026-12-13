# 3060を止めずに3070を解放する設計

状態: 段階的実装中。GPU検証は未実施。2026-12-12。

**言語方針（2026-12-12更新・以下の旧プロトタイプ記述に優先）:** 新規の着脱制御・lease・プロセス管理はRust、expert計算・メイン側のdispatch・GPUワーカーはC++/CUDA。Pythonの新規制御実装は移行用の参照に限定し、本番機能には組み込まない。既存ランチャー・APIを含む全体のRust/C++移植を行う。詳細・完了条件は NATIVE_MIGRATION.ja.md を優先する。

## 目的

RTX 3060でSync-StrataのLLMを常時動かす。RTX 3070は、空いている間だけエキスパート計算を補助する。ComfyUIまたはkukkiriの処理前に3070をLLMから完全に解放し、画像処理後に再参加させる。APIサーバー、3060のモデル、会話状態は維持する。

ここで完全解放とは、LLMに属するプロセスが3070のCUDAコンテキスト、VRAM割り当て、実行中の仕事を保持しないこと。OSの画面表示や他アプリの使用量までゼロにする意味ではない。

応答速度や切り替え時間の実測値はまだない。切り替え時に安全な計算境界を待つ短い遅延は許容するが、モデルの再ロード、API切断、会話の消失は許容しない。

## 調査の基準

アプリ: `hiruhiru2005/sync-strata` の `22b5db9ddd60768fab3a33cb19fbde36084e2dec`。
同梱エンジン: `hiruhiru2005/sync-strata-engine` の `824dc0a7811456465bb9864c676381c2d7c72b5f`。アプリの `engine/` はサブモジュールであり、アプリだけをフォークしてもエンジン変更は保存されない。

以下はこのコミットを読んだ静的な調査結果であり、実機での動作保証ではない。

| 場所 | 確認した内容 | 設計への影響 |
| --- | --- | --- |
| `app/launcher/sync_env.py` | NVIDIAの一覧と選択を扱う | UUIDでメインと補助を明示する設定を追加する |
| `app/launcher/sync_launch.py` | 選んだGPUを設定の単一 `gpu` に渡す | メインとワーカーで別々の環境を作る |
| `app/launcher/engine-template.json` | resident experts、KV grow、Sync形式関連の環境設定を使う | 既存の単GPU経路を基準にする |
| `engine/serve/server.py` | 子プロセス環境、推論API、制御を扱う | 補助ワーカー管理と制御APIの接続点 |
| `engine/src/program/generate.cpp` | helper、peer、層分割、VRAM操作の経路がある | 既存の分散方式をそのまま動的離脱と扱わない |
| `engine/src/core/remote_experts.cpp` | `expert_layout().any_mixed()` を拒否する | Syncのエキスパート別形式を扱う実装が必要 |
| `engine/src/core/peer_experts.cpp` | 同じ混合形式の制約がある | `--peer-device` を足すだけでは実現しない |

参照元: [アプリ](https://github.com/hiruhiru2005/sync-strata/tree/22b5db9ddd60768fab3a33cb19fbde36084e2dec)、[エンジン](https://github.com/hiruhiru2005/sync-strata-engine/tree/824dc0a7811456465bb9864c676381c2d7c72b5f)。

## 採用する構造

CUDAを使う。3060のメインプロセスと3070の補助プロセスを分離する。モデルの層は分割しない。補助に渡すのは、CPUでも計算できる独立したrouted expertの仕事だけとする。

```mermaid
flowchart LR
  A[チャット・エージェント] --> S[既存APIサーバー]
  S --> M[メインエンジン / RTX 3060]
  M --> C[CPU expert計算 / RAM・モデルファイル]
  M <-->|CPU共有メモリ IPC| W[補助ワーカー / RTX 3070]
  B[GPU利用調停サービス] --> W
  B --> J[ComfyUI・kukkiriの起動ラッパー]
```

メインは起動前から `CUDA_VISIBLE_DEVICES=<3060のUUID>` とし、3070にCUDAコンテキストを作らない。ワーカーは `<3070のUUID>` だけを見せる。NVMLによる監視とCUDAによる計算用デバイス初期化を区別する。CUDAのローカル番号は各プロセスで0になるため、設定・ログ・APIでは物理UUIDを使う。

3060がモデル本体、attention、KV、MTP、ルーティング、会話状態を所有する。補助キャッシュはモデルの読み取り専用データのコピーであり、会話の唯一の状態を置かない。補助がなくても選んだモデルとコンテキストで3060単独推論が成立することを起動時に確認する。

3070はモデルファイルから独自にキャッシュを読む。初期実装ではプロセスをまたぐCUDA IPCやP2Pを使わない。ホスト共有メモリで入力と結果を交換する。Windowsの非P2P環境を前提にでき、メインが3070を初期化する事故を避けられる。転送費用が利益を超える場合は補助を使わない。

同一プロセス内の `cudaDeviceReset()` を完全解放の主手段にしない。CUDAグラフや共有ライブラリの参照が残りやすく、エラーの影響も3060に広がる。3070ワーカーを終了させることを解放の境界とする。

## 計算の受け渡し

最初はdecodeのみ。prefillの補助、層分割、共有CUDAグラフ、複数補助GPUは後続課題とする。MTPでは検証窓を完了するか、未確定の候補を破棄して同じ入力から計算をやり直せる境界を定義する。候補や未確定の状態を会話へコミットしない。

タスクには `worker_generation`、`task_id`、`request_id`、`step_id`、`layer_id`、token位置、expert番号、入力形状、形式ID、量子化メタデータ、ルート重みを付ける。モデル・pack・レイアウト・プロトコルのハッシュを起動時に照合する。形状や長さは受信側でも検証する。

Sync-XS/S/Mはエキスパートごとの形式、スケール、変換情報を保持して同じ演算を行う。既存の混合形式拒否を消すだけの変更は禁止する。CPUと3060の既存経路を参照し、各形式の読み込みと3070のカーネルを検証してから有効にする。

補助結果は専用ステージング領域に書く。メインだけが結果を採用し、expertごとの完了ビットで二重加算を防ぐ。失敗・タイムアウト時は当該タスクを失効させ、同じ入力をCPUまたは3060で再計算する。遅れて到着した結果と古いgenerationの結果は破棄する。加算順を固定し、補助の完了順で変えない。

補助へ渡す仕事の数、共有メモリ、転送、待ち時間には上限を設ける。CPUの正本やモデルファイルへのアクセスは補助参加中も維持する。補助のためにRAM上の唯一のexpertを捨てない。追加のRAM・ページ固定・コミット使用量を予算に含める。

## 状態遷移と解放

`DISABLED -> DETACHED -> ATTACHING -> READY -> DRAINING -> DETACHED`。
初期化失敗や異常終了は `FAULTED` を記録し、メインは単GPU経路へ戻る。外部利用中は `LEASED` として、ワーカーを起こさない。

1. 画像処理ラッパーがGPU利用権を要求する。調停サービスが世代番号を更新し、新しい補助タスクの受付を止める。
2. 実行中のタスクを期限まで待つ。通常は層またはMTP検証窓の安全な境界で反映する。
3. 期限超過時は未完了タスクを失効させ、メイン側で再計算する。部分結果を採用しない。
4. ワーカーを正常終了させる。応答しなければ、そのワーカーのプロセスツリーだけを終了する。LLM全体や他のpythonプロセスは対象にしない。
5. ワーカープロセス終了を確認する。可能ならNVMLで該当PIDの3070使用が消えたことも確認する。WDDMではPID別メモリが取得できない場合があるため、監視不能を0使用と偽らない。
6. GPU全体の空きVRAMが画像ジョブの要求を満たすことを確認し、利用権を返す。解放未確認・容量不足なら画像処理を開始せず、理由を返す。3060のLLMは継続する。
7. 画像ジョブ終了後、外部モデルもアンロードしてから利用権を返す。ComfyUIはキューが空でもモデルが常駐しうる。kukkiriの解放方法は実際の版を調査し、未対応ならプロセス終了または手動復帰を使う。
8. 利用権がなく、必要な空きVRAMが確認できたらワーカーを再起動する。キャッシュを段階的に戻す。READYになるまでメインは単GPUで動く。

ワーカーはWindows Job Objectに所属させ、親の異常終了時も子が残らないようにする。再起動前には旧generationの終了を必ず確認する。ドライバー全体の障害は3060にも波及し得るため、プロセス分離で全GPU障害まで隔離できるとは主張しない。

## 外部アプリとの取り決め

GPU使用率の監視は補助的な保護に使う。画像アプリが先に大量確保すると競合するため、確実な経路は「利用権取得完了後にジョブ投入」とする。ラッパーを通さない操作の無競合は保証しない。

ComfyUIはAPIに `/prompt` を投げる手前で取得し、対象ジョブとキューの終了・必要なモデル解放を確認して返却する。kukkiriは版と起動方式を確認後、ジョブ単位のフックか起動ラッパーを選ぶ。最初から存在未確認のAPIを前提にしない。

複数の外部ジョブを参照カウントと個別lease IDで追跡する。leaseの期限切れだけでGPUを取り戻さない。クライアントが落ちても画像処理の子が動いている可能性があるため、プロセス終了と空き容量を確認し、判断不能ならDETACHEDを維持する。サービス再起動時も同様に保守的に開始する。

## 新設する制御API案

以下は提案であり、現在のSync-Strataでは使えない。loopback限定とし、APIキー・Content-Type・Origin検証を既存の制御APIと揃える。任意コマンド実行APIにはしない。

| API | 内容 |
| --- | --- |
| `GET /v1/helper/status` | 状態、UUID、generation、ワーカーPID、キャッシュ量、inflight数、lease、失敗理由 |
| `POST /v1/helper/leases` | `owner`、`device_uuid`、`required_free_mib`、`idempotency_key` を指定して解放を要求 |
| `GET /v1/helper/operations/{id}` | 解放・参加操作の進捗確認 |
| `DELETE /v1/helper/leases/{id}` | 外部利用の終了を通知。ほかのleaseがあれば再参加しない |
| `POST /v1/helper/attach` | 明示的な再参加要求。lease中は409 |

解放要求は202とoperation IDを返す。成功条件はoperationの `state=detached`、`worker_exited=true`、`inflight=0`、画像処理に必要な空きVRAMの確認。単なるHTTP 200やGPU使用率0%は解放完了を意味しない。入力不正400、認証失敗401/403、競合409、期限超過は失敗operationとして理由を残す。再試行はidempotency keyで重複生成を防ぐ。

設定案: `helper.enabled=false` を既定にし、`primary_uuid`、`helper.uuid`、`helper.cache_mib`、`helper.min_free_mib`、`helper.drain_timeout_ms`、`helper.task_timeout_ms` を追加する。3060と3070が同一UUID、補助にしか載らない本体設定、未対応形式は起動前に拒否する。GPU番号の入れ替わりで役割を逆転させない。

CLI案: `sync helper status`、`sync helper detach`、`sync helper attach`。手動detachも内部では解除されるまで残るleaseとして扱い、自動参加と競合させない。

## 変更箇所とリポジトリ

アプリのフォークとエンジンのフォークを別々に持つ。設計確定後、エンジンの実装コミットへ `.gitmodules` のURLとgitlinkを更新する。設計だけの段階では上流のgitlinkを変更しない。

| 対象 | 変更案 |
| --- | --- |
| アプリ `sync_env.py` / `sync_launch.py` | UUID選択、単GPUメイン環境、補助設定、対応エンジン能力確認 |
| アプリ `sync.py` / 設定画面 | 状態、手動解放、再参加、外部利用中の表示 |
| エンジン `serve/server.py` | lease API・管理サービスとの接続。推論の長いロックで解放要求を塞がない |
| 新規 `serve/helper_manager.py` | ワーカー管理、状態遷移、認証された制御、Job Object、再起動管理 |
| 新規 `src/program/helper_worker.cpp` | 3070のみを初期化する専用実行ファイル |
| 新規 `src/core/helper_client.cpp` と対応ヘッダー | メイン側のIPC、期限、generation、結果の一度だけの採用 |
| `src/program/generate.cpp` とexpert dispatch | CPUへ戻せるタスク分配、安全な境界、単GPUへの復帰 |
| expertレイアウトとCUDA expertカーネル | Sync形式ごとの検証、補助での同一メタデータ使用 |
| packaging / update処理 | フォークのビルドと能力バージョンを照合。上流更新で拡張だけが消えない仕組み |

既存remote/peerコードは形式の扱いやカーネルの参考にするが、同一プロセスで3070を保持する構造は採用しない。能力ネゴシエーションがない古いエンジンでは、機能を無効にして明示する。

## 実装段階

1. **単GPU基準**: 3060単独でSync-XS/S/Mの必要な構成を確認。UUID固定と3070未使用を検証する。
2. **制御面**: GPUなしの偽ワーカーでlease、IPC、世代管理、異常終了、同時要求を検証する。
3. **3070単体**: 同じSync packからexpertを読み、CPU・3060の出力と比較する。形式ごとの検証が通るまでメインへ接続しない。
4. **decode補助**: 小さいキャッシュと少数タスクで接続。失敗時の再計算とMTP状態の保護を確認する。
5. **解放・復帰**: 応答中のdetach、ワーカー強制終了、連続切り替え、外部VRAM確保と併走する。
6. **外部連携**: ComfyUIとkukkiriの実際の版でラッパーを実装し、LLMから実行・結果取得まで確認する。
7. **性能判定**: 3060単独より実際に有利な範囲だけ自動参加させる。負ける場合は補助を使わない。

## 受け入れ条件

- 同じAPI接続で長い会話とツール呼び出しを継続しながら、解放・再参加を最低100回行う。メインPID・会話状態を維持し、切断・ハング・二重加算・重複ツール実行がない。
- DETACHEDではワーカーが終了し、メインは3070にCUDAコンテキストを作っていない。可能な監視手段と画像アプリの実メモリ確保で検証する。観測できない項目を成功扱いしない。
- decode、prefill中、MTP窓中、キャッシュ補充中、キャンセル中の解放と、ワーカー停止・IPC切断・OOM・古い結果到着を含める。prefillは当初メインのみだが、並行する制御の停止や競合を検証する。
- Sync形式ごとのexpert数値比較、greedyの短い決定的リプレイ、長い文脈・日本語・コード・ツールJSONを検証する。CPU/GPUの丸めによる差を測定し、無根拠にbit一致や品質不変を宣言しない。
- 同じモデル・文脈・tail skip・電力設定で単GPUと比較し、decode、TTFT、IPC時間、RAM/VRAM、解放p50/p95/最大、復帰時間を記録する。3070参加の効果はPCIe帯域とCPU性能に依存する。
- 画像処理中も3060で追加指示と結果処理ができる。画像側の速度・OOMも専用GPU時と比較する。RAM帯域や電力の共有による影響は別に記録する。

## 未確定事項

CPU、RAM容量、3060のVRAM容量、PCIe接続幅、画面接続先、kukkiriとComfyUIの版・起動方法は未確認。モデルや個人環境のパスは公開文書へ埋め込まない。これらを確認し、3060単独の成立、RAM予算、カーネル互換性、補助の採算を実装開始時に測る。

同じLLMプロセスを止めずに3070を完全解放する要求には、補助ワーカー方式が適している。ただし、この文書は実装方針であり、既存フォークに完成済みの機能があるという意味ではない。

## 段階1の実装契約（先行PR）

- [x] ランチャーのNVIDIA検出で物理UUIDと実際のindexを取得する。
- [x] 環境変数 `SYNC_PRIMARY_GPU_UUID` で明示選択する試験用の入口を追加する。未設定では既存の自動選択を維持する。設定したUUIDが不明・重複・非対応なら別GPUにフォールバックせず停止する。
- [x] 起動の設定とVRAM見積もりが同じ物理GPUを参照する。CUDA子プロセスにはUUIDを渡し、設定の `gpu` は既存エンジンとの互換性のため物理indexを保持する。
- [x] GPUなしの単体テストを追加する（実行未確認）。
- [ ] 旧エンジンのUUID指定時のテレメトリ、実機でのCUDA隔離と単GPU推論を確認する。
- [ ] エンジンフォーク作成後に制御面・ワーカー・expert dispatchを実装する。上流gitlinkは変更しない。

この段階では補助GPUの動的参加・解放は提供しない。既存の稼働中エンジンに設定を適用するには再起動が必要。

試験手順（Windows PowerShell、既存エンジン停止後）:

```powershell
nvidia-smi --query-gpu=index,uuid,name --format=csv
$env:SYNC_PRIMARY_GPU_UUID = 'GPU-<3060の実際のUUID>'
sync env --json
sync up --api-only
```

単体テスト: リポジトリルートで `python -m unittest discover -s app/tests -p test_primary_gpu.py`。試験を終了する際は `Remove-Item Env:SYNC_PRIMARY_GPU_UUID` で自動選択に戻す。GPU識別・設定の変更は確認用であり、実機検証完了を意味しない。

## 段階2a: GPUなしの制御状態機械

エンジンのフォークが準備できるまでは `app/launcher/helper_state.py` に副作用のない制御コアを置き、エンジンの制御サービスへ移植する。実際のAPI・GPU・プロセス操作にはまだ接続しない。

- 起動時はDETACHEDだが外部利用の有無は不明。参加開始には外部利用なし・旧ワーカー終了・空き容量確認を呼び出し側から明示する。
- 受付停止とgeneration更新は同じロック内で行う。READYでのみタスクを受付け、結果採用は同じgenerationの未完了タスクにつき一度。DRAININGに入った時点で未完了タスクを失効（再計算対象とする）。この先行方式は安全性優先であり、境界待ちによる最適化は後続。
- lease要求は個別のoperationとして記録し、同じownerとidempotency keyで同一要求を再利用する。内容が異なる再利用は拒否する。既存lease中も新規要求ごとに空き容量を確認する。
- 解放成功には旧ワーカー終了、未完了仕事なし、必要な空きMiBの確認が必要。確認不能なら失敗し、参加は自動で行わない。返却後も外部利用の終了と空き容量の確認は別途必要。
- 古いgenerationのready通知・結果は拒否する。状態機械はプロセス終了やVRAMを自ら観測しないため、管理サービスが検証した事実を渡す。永続化・Job Object・タイムアウト・IPC・認証・実機試験は後続。

検証: 前回の7件成功・Git blob SHA一致の記録は実行ログを確認できないため撤回し、再検証対象とする。段階1のテスト・統合テスト・GPU試験は未実施。現状はプロトタイプで、operation履歴の保持上限・再起動時の永続化、実際の結果採用と同期する境界、GPU状態観測と予約の競合解消は管理サービス実装時の必須課題とする。

## 段階2b: ワーカー管理アダプター

GPUのない試験用の管理層を `app/launcher/helper_manager.py` に置く。単一の補助UUIDを扱い、プロセス操作は注入したワーカーアダプターに限定する。本番のJob Object、CUDA、IPC、非同期HTTPは後続。管理層は同期的な試験用で、推論タスクの受付・結果採用は状態コアのロックで独立する。

- ワーカー生成はGPU UUIDだけをCUDAに見せる子環境を使用する。ワーカーアダプターは未起動のインスタンスを返し、管理側が参照を保持してから起動する。起動失敗・異常終了時は状態をFAULTEDとし、終了未確認のワーカーを手放さない。
- attachは外部利用なしの確認、VRAM観測、旧ワーカー終了の全てを必要とする。ready通知はアダプターが検証した場合のみ受理する。
- lease取得時は受付停止を先に実行し、失効タスクを呼び出し側へ返す。ワーカー停止・終了確認の後にVRAMを観測する。観測不能または停止失敗ならleaseを付与しない。同時lease要求は管理ロックで直列化する。
- lease返却は自動attachを行わない。冪等な再要求ではワーカー停止や観測を繰り返さない。プロセス操作のタイムアウトはアダプター側の契約とし、実装前に本番接続しない。
- 試験用アダプターはGPU解放の実証ではない。予約容量の扱い、結果採用の原子性、履歴上限、永続化は引き続き本番統合の必須課題。

### 段階2a・2bの再検証結果

Python 3.13.5で `python -m unittest discover -s app/tests -v` を対象4ファイルのローカル再現環境に対して実行し、状態コア7件＋管理アダプター8件＝15件成功（0.011秒）。DNS制約によりリポジトリ全体はcloneできないため、以下のGit blob SHAとローカルのgit hash-objectの一致を確認した。

| ファイル | Git blob SHA |
| --- | --- |
| app/launcher/helper_state.py | 49c1ef916fb27cd60a5c7426379d161b778493b0 |
| app/launcher/helper_manager.py | 0a26a8b5f1a352713d61332e2d3d35d551851c43 |
| app/tests/test_helper_state.py | 52e3d5c8af60f62f7e88df9236c2e4e92c2447ce |
| app/tests/test_helper_manager.py | 916b7fa278d4df6f1c812c9c1eb0f0bc2dba05cd |

生存確認不能時もFAULTEDへ遷移し、ワーカーの終了確認まで参照を保持する。予期しない終了後の再参加ではpollが返す失効タスクを呼び出し側で処理する必要がある。今回の試験は偽ワーカーのみ。段階1テスト、Windows Job Object、実際のCUDAワーカー・解放、IPC、API、expert数値比較は未検証または未実装。

## 段階2c: Windows Job Objectによるプロセス隔離

- 管理側の固定コマンド（絶対パスの実行ファイル、shellなし）を使用し、WindowsではJob Objectに所属させてから実行を開始する。CREATE_SUSPENDEDで生成し、KILL_ON_JOB_CLOSEを設定したJobに割り当て、成功後だけResumeThreadする。親の異常終了でJobハンドルが閉じる場合にも子を残さない。Jobへの割当失敗時は停止したままのプロセスを終了させる。
- プロセスの起動とモデル準備完了は別。試験用プロトコルではワーカーごとの専用一時ディレクトリ内のreadyファイル（内容はランダムなnonce）で準備完了を通知し、stopファイルで正常終了を要求する。環境変数でパスとnonceを渡す。これはローカルの信頼済みワーカー向けで、本番のモデル・pack・レイアウトハッシュ検証やexpert IPCではない。
- 期限までに正常終了しない場合はそのJobだけをTerminateJobObjectする。JobのActiveProcesses=0とルートプロセスの終了を確認するまで、ハンドル・ワーカー参照を保持し、解放成功としない。ルートのみ終了して子が残る場合は生存状態不明として管理層をFAULTEDにする。
- Windows以外ではこのアダプターを起動不可とする。Windows APIの実機検証は別途必要。偽Jobバックエンドでready/stop/強制終了/観測不能の契約をテストする。本番APIやエンジンへの接続は行わない。

### 段階2cの検証結果

Python 3.13.5 (Linux) で、新規 `test_helper_process.py` の7件を実行。6件成功、Windows専用実プロセス試験1件skip（0.189秒）。今回実行した2ファイルのGit blob SHAをGitHubで再取得し、ローカルのgit hash-objectと一致することを確認した。

- `app/launcher/helper_process.py`: `6201422d5d8c3e1962ab5cd69c755b4e8e0de354`
- `app/tests/test_helper_process.py`: `f95eb4beaeab025870876f2efc3000e55833f5cd`

Windows実機・親の異常終了試験は未実施。CREATE_SUSPENDEDとJob割当の間に親が異常終了した場合、未実行の子が残り得る（CUDA初期化はまだ行われない）。本番化前に原子的なJob割当（PROC_THREAD_ATTRIBUTE_JOB_LIST等）と起動失敗時のクリーンアップを検証する。準備完了タイムアウト後のワーカーは、終了確認まで管理側で参照を保持し、停止を別途要求する必要がある。この段階では制御コアとの実プロセス統合試験、GPUメモリ解放の確認、IPC、エンジンへの接続は未実施。

## 段階2d: 共有メモリIPCの先行プロトタイプ

- GPUなしでC++実装へ移植できる固定長バイナリヘッダーとメモリマップを検証する。初期版はOS共通のファイル-backed mmapで、generationごとの専用ディレクトリ・タスクごとの一意なファイルを使う。共有メモリ性能・ページ固定は未検証。
- ヘッダーはlittle endianの magic (4 bytes: SHP1)、generation/task_id (各uint64)、payload length (uint32)。入力と結果は別ファイル、結果はflush後に一時ファイルをatomic renameして公開する。単一の信頼済みワーカーのみが結果を書き、メインのみが採用する。任意の外部アプリ向けAPIではない。
- タスクIDは同じgeneration内で再利用しない。メイン側の受付数・payloadサイズを固定上限に制限し、タイムアウト・取消後の結果は採用しない。失効した領域もworker終了まで再利用しない（遅延書き込み防止）。上限に達したらCPUへ戻す。本段階は安全優先でgeneration当たりの総タスク数を制限するため、本番の再利用可能なリングバッファは別途必要。
- closeによるファイル削除はワーカー終了確認後だけ許可する。プロセス間の往復は別Pythonプロセスで試験し、ヘッダー不正・重複・遅延・上限をテストする。expert演算メタデータ・ハッシュ交渉・状態コアとの原子的な結果採用・実CUDAワーカーは後続。

## 段階2e: Rust/C++への移行

- `app/helper-native/control` にRustの制御ライブラリ、`app/helper-native/protocol` にC++側の共通バイナリ契約を置く。現時点は独立した試験用モジュール。将来はRustの管理サービスと既存APIの薄い接続、C++のエンジンフォークへの組込みを行う。
- 言語境界ではC++のstructメモリ表現を直接共有しない。SHP1の24-byteヘッダー（4-byte magic, 8-byte generation, 8-byte task ID, 4-byte payload length）をlittle endianで明示的にencode/decodeする。IDは非ゼロ、payloadは設定上限以下、フレーム長は厳密一致。Rust/C++共通の固定バイト列をテストする。
- Rust側でまず状態管理・期限・leaseを移植し、Windows Job Objectと共有メモリのライフサイクルを次に移植する。C++側は同じIPC契約からexpertのメタデータ・形式検証を追加する。Python試作は移植後に削除し、二重の本番コードを残さない。
- Rust側にCUDAを直接持たせず、補助プロセスのC++/CUDAに閉じ込める。依存を増やさず、IPCの本番仕様は安全性・実測性能を確認して確定する。

検証: C++17のフレーム単体テストをGCC 14.2でコンパイル（-Wall -Wextra -Werror -pedantic、ASan/UBSan有効）し成功。Rustのフレーム実装とテストも追加したが、検証環境にrustc/cargoがないため未実行。Rust/C++間の実通信・制御移植・CUDA統合は未完了。

## 全体ネイティブ移植への拡張

従来の「既存Pythonランチャー/APIは対象外」という制限を撤回する。全体計画は [NATIVE_MIGRATION.ja.md](NATIVE_MIGRATION.ja.md) に集約する。Python試作と既存Python実行経路は同等機能の確認後に廃止する。現時点では既存経路を削除しない。
