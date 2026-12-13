# Sync-Strata 全体ネイティブ移植

状態: 未完了。2026-12-12。DETACHABLE_HELPER_GPU.ja.md の言語・移植範囲に関する旧記述に優先する。

## ゴール

Pythonの実行時依存をなくす。既存のC++/CUDA推論エンジンとRust/Tauri UIを維持し、制御・CLI・HTTPサーバー・OS統合・インストーラー・更新・モデル管理はRustへ、テンソル演算/量子化/推論ホットパスはC++へ移植する。既存Web UIはそのまま利用する。開発・配布ツールと現役テストも対象。過去の実験結果に含まれるPythonソースは再現性のため履歴資料として保持するが、本番やビルドに依存させない。実験ツールが現役かは分類時に確認する。

## 棚卸し

移植開始時点のアプリブランチとengine gitlink 824dc0a7811456465bb9864c676381c2d7c72b5f の再帰Gitツリーから集計（拡張子 .py、テスト・過去の実験含む）。

| 対象 | Pythonファイル | 合計bytes |
| --- | ---: | ---: |
| アプリ | 41 | 651739 |
| エンジン | 847 | 11244670 |

エンジンは serve 110、strata_cli 37、strata_control 63、tools 254、tests 162、bench 168、その他53。ファイル数は現役機能数を意味しない。engineフォークへの書き込み権限がないため現状は参照のみ。Issuesも無効のためこの文書とPR #1で追跡する。

## 実装順序

- [ ] Rust制御コア: generation/task ID、受付、期限、結果一回採用、lease、異常終了、履歴上限。
- [ ] Rust OS/GPU層: UUID、プロセス/Job Object、VRAM観測、RAM、CPU、ポート、共有メモリ。C++とのIPC。
- [ ] RustアプリCLI: sync_env, sync_ctx, sync_mem, sync_i18n, sync_home, sync_launch, sync_remote, sync_update, sync.py, dsh_host, lintune, wintune, ramsqueeze, oscompat, model_dl。実際の入口と設定形式を確認する。
- [ ] エンジンフォーク: serve/server.py と serve各モジュール、strata_cli、strata_control、setup/ハーネス、既存C++エンジンとの通信。HTTP/SSE/認証・ツール呼出し・会話・MTP互換を維持。
- [ ] C++/CUDA補助GPUのexpert worker/dispatch/CPU fallback。Rust制御との統合。
- [ ] Rustインストーラー・更新・配布・モデル取得、現役pack/量子化ツールのC++/Rust移植、開発ツールとテストの置換。
- [ ] Windows/Linuxのクリーン環境でPythonなしにインストール、起動、推論、更新、削除を試験。Mac/AMD/Intel等は既存対応範囲を確認し回帰させない。Python実行経路・同梱物・起動設定を削除。

## 移植ルール

旧実装と同じ入力・出力・副作用をfixtureに固定し、Rust/C++側のテストを先に作る。互換性確認前に既存経路を切り替えない。新規制御ライブラリは app/helper-native/control を使い、同一機能の恒久的な二重実装はしない。Rustの最低バージョンは既存Tauri側に合わせ1.77を当面の基準とする。追加依存は必要な範囲に限定する。ネットワーク/認証・配布検証・モデル形式の意味を変更しない。

### 最初の移植単位

状態コアのRust移植。generationとtask IDは非ゼロ、オーバーフロー時は失敗。操作IDとlease IDはプロセス内単調採番（本番APIの外部IDには別途安全なopaque IDが必要）。履歴は上限到達時に新規受付を拒否し、既存の冪等要求は応答する。再起動を跨ぐ永続化・API認証・VRAM予約・結果コミットの同期は統合時に実装。Rustライブラリでは &mut self による単一所有を採用し、複数スレッドの共有時は呼び出し側のMutexで囲む。

### 次の移植単位: NVIDIA検出の純粋関数

sync_env.py の _nvidia のCSV形式、ENGINE_BY_CC、_pick_nvidia、明示UUID選択をRustへ移植する。GPU不在・重複UUIDは失敗し、明示選択では他GPUへ自動変更しない。物理indexは列から読む。VRAMは整数MiBで保持し、表示用GiBの丸めは後の互換JSON層で行う。自動選択時の順位は既存の対応有無、非experimental、丸めたVRAM GiB、CCの順、同順位は先頭。異常CSV（非有限数・負値）は除外する。AMD/Intel・driver/CPU/RAM検査、実際のnvidia-smi起動・タイムアウト・JSON契約は後続であり、今回の関数だけでランチャーを置換しない。

## 2026-12-12 実装記録

- Rust制御コア `app/helper-native/control/src/state.rs` とGPU検出・選択 `src/gpu.rs` を追加。外部crate依存なし。先に `tests/state.rs` 4件、`tests/gpu.rs` 4件を追加。既存frameテスト2件と合わせ10件のRustテストを用意した。
- 確認コマンド: `cargo test --manifest-path app/helper-native/control/Cargo.toml`、`cargo fmt --manifest-path app/helper-native/control/Cargo.toml -- --check`。実行環境でcargo/rustcが見つからないためビルド・実行は未確認（静的確認のみ）。fmtも未確認。Windows/Linux実機未検証。
- 今回はライブラリの移植のみ。既存Pythonの起動経路・パッケージング・engine gitlinkは未変更。旧コードの削除は互換テストと接続の確認後。状態履歴の上限到達時は新規操作を拒否するため、サービス本番化前に安全な履歴の永続化/廃棄方針を実装する。GPU検出の整数MiBはnvidia-smiの通常出力を想定し、既存のfloat入力と異なるため互換fixtureを拡充する。

### 移植単位: GPU観測・ワーカー管理

- RustのGPU観測は固定nvidia-smi引数を使用。呼び出し側から絶対パスを指定し、shellを経由しない。stdoutは1MiB以下、stderrは破棄、10秒以内に終了確認と出力読取りを行う。失敗時は観測不明とする。Windowsはウィンドウ非表示。直接子の停止のみを扱い、任意の子孫を起動するコマンドには使わない。OSによるプロセス生成/kill/wait自体の厳密な期限は保証しない。
- GPU空き容量は物理UUIDを指定し、UUIDと整数MiBの1行のみを受理する。N/A・重複・別UUID・失敗はNone相当。GPU全体の空き容量であり外部利用の終了証明ではない。
- Rust管理層はWorker traitに未起動インスタンスを渡し、起動前に参照を保持する。生存確認はRunning/Exited/Unknownの区別を行い、UnknownではREADYを維持しない。GPU UUIDを正規形式で検査し、メインと同じUUIDなら拒否（大文字小文字を区別しない）。startは準備完了を検証してから成功、stopは終了要求のみ、終了確認は別途行う。失効タスクを呼び出し側に返し、停止失敗時にはleaseを発行しない。管理層は単一所有で同期型の試作。本番Windows Job Object/IPC・非同期API・実CUDAは後続。
- CIはRustテストのビルド確認を目的として、変更対象を絞った短時間のLinux/Windowsジョブを追加できる場合に限る。実行結果を取得できない場合は成功扱いしない。

### GPU観測・管理層の実装記録

- `src/probe.rs`: 絶対パスのnvidia-smi起動、固定引数、出力上限、タイムアウト、UUID照合、空きMiB観測、ドライバー版比較を追加。
- `src/manager.rs`: Worker traitを用いた起動・停止、世代失効、旧ワーカー保持、異常終了、同一GPU拒否、冪等leaseを追加。まだ実Windows Job Objectアダプターはない。
- `tests/probe.rs` 2件と `tests/manager.rs` 4件を先行追加（計16件のRustテスト）。実nvidia-smiの起動・タイムアウトは未試験。
- `.github/workflows/native-helper.yml` を追加。Linux/WindowsのRustテストとLinux C++17テストを、対象パス変更時のみ実行する。各ジョブのtimeoutは5分。ローカルcargo/rustc未検出、GitHub Actions run一覧も確認時点で0件。したがって今回のコンパイル・試験結果は未確認。
- Issues無効、engineフォーク未作成。既存Python起動経路は変更していない。実際のプロセス隔離・共有メモリ・HTTP・推論統合を次の移植単位とする。

### 移植単位: Windows Job Object

前回のCI run 48928200335 (head d1237803300da66c8a5068227e857ef0a1c92d62) は success。今回の変更とは区別する。

Windows専用のRust Worker実装を追加する。外部crateなしのWin32 FFIでハンドルをRAII管理。PROC_THREAD_ATTRIBUTE_JOB_LISTを使いCreateProcessW時点でJobへ原子的に所属させる（Windows 10以降）。KILL_ON_JOB_CLOSEを設定し、Job設定または起動が失敗したら起動失敗とする。shellを介さず絶対パスから実行し、子環境は親を継承してCUDA_VISIBLE_DEVICESとCUDA_DEVICE_ORDERを上書きする。準備完了は専用ディレクトリのreadyファイル、正常停止はstopファイル（前のPython試作と同じ契約、専用ディレクトリを毎回新規作成し再利用しない）。nonceは呼び出し側の信頼済みワーカーに渡す識別子で認証ではない。起動中/停止中の期限は観測ループの期限でありOS APIの厳密な時間上限ではない。Jobの全プロセス終了とルート終了の両方を確認するまでExitedを返さない。停止失敗時はハンドルを維持し、Drop時はJobハンドルを閉じる。GPU初期化・モデルハッシュの実検証は後続。

Windows実プロセス試験はRustテストバイナリ自身をワーカーとして起動し、ready/stop、強制停止、子孫を含む終了を確認する。実GPUなし。非Windowsではモジュールを公開しない。CLI/本番起動経路は未接続。

### Windows Job Objectの実装・検証記録

- `src/windows_job.rs` にWindows 10以降のJob Objectアダプターを追加。外部crateなし。生成時にJOB_LISTでJobへ所属、KILL_ON_JOB_CLOSE、子環境のGPU UUID固定、ready/stop、期限後のJob単位強制終了、全プロセス終了確認を実装。Worker traitに接続済みだが本番エンジンとは未接続。
- `tests/windows_job.rs` を先行追加。CI [48929281925](https://github.com/hglasswater-boop/sync-strata/actions/runs/48929281925) の head `af81cd7c3ad0c04749f543c6b71a23ee7b6f6518` について各ジョブ結果とRustログを確認。Windows Rust 20件成功（うち4件はWindows専用テスト登録、child_entryは起動用fixture）、Linux Rust 16件成功、Linux C++17成功。正常停止・子孫を伴う強制終了・既存ディレクトリ保護をWindows CIで確認した。
- 親の強制終了時のJob解放、実CUDA/VRAM、実機・本番API・エンジン統合は未試験。親異常終了後の一時ディレクトリ回収も後続。今回は既存Python経路を削除しない。Issues無効、エンジンフォーク未作成の制約は継続。

### 移植単位: mmap IPCと試験CLI

- Rustの `ipc` はSHP1フレームを専用ディレクトリの `<task>.request` / `<task>.result` に格納する。固定長・little endianヘッダーは既存codecを使う。所有者が新規作成したディレクトリだけを削除する。ローカルの信頼済み単一writerを前提とし、公開後は内容変更・切詰めを禁止する。外部から書き込める場所に配置しない。
- Rust側はWindows/Linuxの読み取り専用mmapを使用する。公開は一時ファイルへの完全な書込み後、同じディレクトリでhard linkにより既存結果を上書きせず行う。Windows NTFS/Linuxのhard link対応ファイルシステムを前提とする。公開失敗はCPUへ戻す。ファイルの再利用はしない。最大64タスク/64MiB合計を超える構成は拒否。タイムアウト・取消・異なる世代・重複結果は採用しない。実際のGPU演算と結果コミットの原子性は後続。mmapを使うのは読取りであり、書込みは通常のファイルI/Oとする。
- C++側の試験workerは同じフレームを読み、payloadを反転して結果を公開する（expert演算ではない）。CIでRustの親からC++実行ファイルへ往復する。Linux/WindowsのRust試験ではRust子プロセスでも往復する。本番の低遅延リング・通知機構は別途必要。
- Rust試験CLIは既存probeを使い `sync-native gpu [--primary UUID] --nvidia-smi ABSOLUTE_PATH` を提供する。出力は選択GPUのindex, UUID, engine, memory MiBのタブ区切り。既存 `sync env --json` の互換実装ではないため切り替えない。

### mmap IPC・試験CLIの実装記録

- `src/ipc.rs` とC++試験ピア `protocol/ipc_fixture.cpp` を追加。マッピングの安全条件を公開APIのunsafe契約として明示し、信頼済みの専用ディレクトリ・公開後不変のファイルに限定。終了確認後の削除を冪等化し、削除済みパスの再利用を破壊しない。
- `src/bin/sync-native.rs` は固定引数でnvidia-smiを実行する試験CLI。Linuxでは偽nvidia-smiによる自動・明示選択を確認。既存CLIの置換は未実施。
- CI [48929842374](https://github.com/hglasswater-boop/sync-strata/actions/runs/48929842374)（head `11fd11390a2cab51fd318681593053c345ed2392`）: Linux Rust 24件、Windows Rust 26件、Linux C++17成功。Rust別プロセス往復（両OS）、Rust/C++別プロセス往復（Linux）、旧世代・期限・重複・ディレクトリの所有権を試験。child_entryは起動用fixtureで件数に含む。実GPU・性能・リングバッファ・本番統合は未試験。CIは重複実行を避けるためpull_requestに一本化した。
- 現段階のIPCはファイル-backedであり、タスク総数を制限する安全性検証用。高頻度のexpert dispatchにそのまま使わない。

### 移植単位: コンテキスト選択

`app/launcher/sync_ctx.py` の parse_context、parse_kv、kv_gib、room_gib、fit、resolve、dsh_numbers の純粋な選択規則をRustへ移植する。設定I/O、YAMLパッチ、実行中のログ監視、CLIのJSON互換は後続。既存の32K/64K/128K/256K、k8v4/k8/k4のエンジン名と別名、VRAM未知時の既定値、選択優先順位、丸め済みKV見積り・要約閾値を保持。入力は文書化されたASCII数値/別名を中心に受け付ける。負のVRAM・非有限数はRust側で明示的に拒否（旧実装と異なる異常値の扱い）。旧Pythonの関数で期待値を採取し、Rustのテストに固定する。現在の見積りは実測による仮の目安であり、移植によってVRAM容量や性能が改善することを意味しない。

### コンテキスト選択の実装記録

- `src/context.rs`: 32K～256Kの入力・KV形式の別名解析、VRAMによる適合判定、組み合わせ自動選択、dsh要約閾値計算をRustに移植。既存の設定値を保持し、未知VRAM時の既定値も同等とした。異常な負値・非有限値は拒否。
- `tests/context.rs`: 旧Pythonの純粋関数を再現して採取した16種類のVRAM条件について、12通りの適合判定・8通りの自動選択・12通りの明示選択を照合する。別名解析と要約閾値を含め3テスト。
- CI [48930164819](https://github.com/hglasswater-boop/sync-strata/actions/runs/48930164819)（head `4447ee579598dd4e472098d333d4e18f31660b90`）: Linux Rust 27件、Windows Rust 29件、Linux C++17成功。両OSでコンテキストの参照テストが成功。子プロセス用fixtureを件数に含む。既存CLI・設定ファイル・YAML・実行時APIには未接続。
- 次の作業: 既存ランチャーのOS/設定処理を移植して互換性を確保。IPCのリング化と実expertワーカー統合は別途実装。エンジンへの変更はフォークへの書き込み権限取得後に開始する。GitHub Issuesの有効化とエンジンフォークは依然として未確認・未作成。移植完了や性能向上は宣言しない。

### 移植単位: OSの既定パスとRAM/CPU観測

oscompat.py の default_home/default_models_dir、mem_gib、cpu_flags を移植する。空の環境変数は未設定扱い。WindowsはLOCALAPPDATA、LinuxはXDG_CONFIG_HOME/XDG_DATA_HOMEを優先し、未設定ならユーザーホームを使う。ホーム不明時はエラー（旧Pythonの未展開 ~ を使わない）。Linuxは /proc/meminfo の MemTotal/MemAvailable（なければMemFree）をKiBからGiBに変換、最初のflags行を読む。WindowsはGlobalMemoryStatusExとIsProcessorFeaturePresent(40/41)を使用し、API失敗は観測不能とする。インストール済みRAM、プロセス管理、ポート、ACLは後続。既存起動経路は変更しない。参照fixtureと実OS観測試験を追加する。

### 移植単位: TCP待受ポートの検出

PR #1で追跡（Issues無効）。oscompat.py の listen_ports を Rust os モジュールへ移植する。TCP接続や外部コマンドを使わず、Linuxでは /proc/net/tcp と tcp6 の状態 0A のローカルポートを16進数から読み、Windowsでは GetExtendedTcpTable の TCP_TABLE_OWNER_PID_LISTENER (3) の IPv4/IPv6 表を読む。重複は集合にまとめる。Linuxで存在しない表は旧実装同様に省略し、その他のI/O失敗・不正な待受行は観測不能とする。WindowsではAPI失敗、不正な行数、サイズ上限超過を観測不能とし、サイズ変化には上限付きで再試行する。従来と異なり観測失敗を空集合とは区別する。ポート取得は瞬間の観測であり、空きポートの予約を保証しない。

先に参照形式のfixture（IPv4/IPv6、非LISTEN、重複、ネットワークバイト順、切詰め）とループバックの実TCP listener試験を追加する。既存Pythonランチャーへの接続は後続。CI結果は実行完了後にPRに記録する。

### TCP待受ポートの検証記録

コミット `252ee7aeff338e17176734b6b8e1d2419cb25e52` の CI [48956287711](https://github.com/hglasswater-boop/sync-strata/actions/runs/48956287711) は completed / success。既存ランチャーへの接続と利用者の実機検証は未実施。

### 移植単位: 搭載RAMの取得

Issues無効のためPR #1で追跡。oscompat.py の installed_mem_gib をRust osモジュールに移す。SYNC_RAM_INSTALLED_GIB が有効な正の有限数なら優先し、空・不正・非有限・非正値はOS観測に戻す（旧実装は非有限・非正値も受理した）。Windowsは GetPhysicallyInstalledSystemMemory のKiB値を優先し、失敗時は SystemRoot 配下のWindows PowerShellを絶対パスで直接起動して Win32_PhysicalMemory の容量合計を取得する。既存の上限付きコマンド実行を共有し、30秒・1MiB上限、失敗は不明。Linuxは sysfs の block_size_bytes と memory+ASCII数字のエントリを使い、online が読めて 1 以外なら除外、読めなければ旧実装同様に数える。空集合・ゼロ・オーバーフロー・観測不能はNone。OS値はGiB小数1桁に最近接偶数丸め。UMA等で減る可視RAMとは区別し、観測不能時の可視RAMへのフォールバックは呼出側の責務。参照値・sysfs fixture・異常入力を先にテストに固定する。既存Python経路は接続・互換検証まで保持。

### 搭載RAM取得の検証記録

コミット `a52b7020aa7922b203588ecc383b5e9c1c0c4718` の CI [48973750195](https://github.com/hglasswater-boop/sync-strata/actions/runs/48973750195) は completed / success。利用者実機とランチャーへの接続は未検証。

### 移植単位: 既存ランチャーのTCP観測をRustに接続

Issues無効のためPR #1で追跡。既存の oscompat.listen_ports() を入口として維持する。移行期間は利用者が信頼するビルド済みsync-native実行ファイルの絶対パスを SYNC_NATIVE_EXE で明示した場合のみRustへ委譲する。PATHから探索しない。固定サブコマンド ports-v1、stdoutは先頭行 ports-v1 に続く10進ポート番号（各行1個、0〜65535）、空集合なら先頭行のみ。未知の観測は非ゼロ終了。引数追加は拒否する。ランチャーではshellなし・5秒timeout・Windows窓なし、終了コードと形式を厳格に検証し、正常な空集合はそのまま返す。未指定・相対パス・起動/応答失敗・不正形式は従来Python観測へ戻す。明示パスはローカル管理者が信頼したバイナリのみ指定すること。旧経路の削除と配布時の既定切替は後続。実行ごとの観測でありポートの予約ではない。CIでは既存Linux/Windowsジョブで実RustバイナリとPython入口をループバックTCP listenerで照合し、失敗時の互換フォールバックも試験する。

### TCPランチャー接続の検証記録

コミット `05354e5ba07b11009ccd010170c468a1d5375c5f` の CI [49046510107](https://github.com/hglasswater-boop/sync-strata/actions/runs/49046510107) は completed / success。実機・配布時の既定切替は未検証。

### 移植単位: 可視RAM・CPU観測のランチャー接続

Issues無効のためPR #1で追跡。既存の oscompat.mem_gib() と cpu_flags() を入口として保持。TCPと同じ SYNC_NATIVE_EXE 明示指定・絶対パス・5秒timeout・ASCII応答・旧経路フォールバックを共通化する。memory-v1 はヘッダーに続き総量と空きGiB各1行（有限、総量>0、0<=空き<=総量）、cpu-v1 はAVX2/AVX512F各1行（0または1）。余分な行・非ゼロ終了・不正値は旧経路へ戻る。RustのRAM観測不能は非ゼロ終了。CPU検出の偽値は旧実装同様に機能なしとして扱う。空き容量は時点ごとに変わるためCIでは実機観測の総量一致と空きの範囲、CPUフラグ一致を確認する。搭載RAM取得（Windows CIMの長い期限を伴う）・設定パス・配布は別の移植単位とし、旧Python実装は互換確認まで保持する。

### 可視RAM・CPUランチャー接続の検証記録

コミット `2798265d3ebdf1c3c6025d9688ce44b6956ecd67` の CI [49046991895](https://github.com/hglasswater-boop/sync-strata/actions/runs/49046991895) は completed / success。利用者実機と配布切替は未検証。

### 移植単位: 搭載RAM・既定パスのランチャー接続

Issues無効のためPR #1で追跡。既存の SYNC_NATIVE_EXE 明示指定方式と共通呼出を使う。installed-memory-v1 はヘッダーと正の有限GiB値1行、または unknown 1行（正常に観測不能と判断した結果はNone、CIMを二重実行しない）。Windowsの30秒CIMを考慮して呼出期限35秒とする。起動/形式異常では旧実装に戻るため最悪時には旧観測の期限も追加される。無効な試験用overrideはRustで無視し、旧経路は変更しない。

home-v1 USER_HOME と models-v1 USER_HOME SYNC_HOME はRustの既定パス関数を呼ぶ。ユーザーホームだけは移行中のPython expanduserで解決し、未展開の ~ は空引数で渡す。LOCALAPPDATA/XDG_CONFIG_HOME/XDG_DATA_HOME は子環境から取得。結果はUTF-8のバイト列を16進小文字にして1行で返すため、非ASCII・空白・改行を含むパスも保持する。UTF-8で表現不能・空・不正な応答・余分な引数は拒否し、既存Pythonに戻す。相対設定値は従来通り受理。ファイルの生成や移動はしない。既存のPython既定値とRust実行結果の比較、override、unknown、異常値、Unicodeパスをテストする。実機・配布・旧経路削除は後続。

### 搭載RAM・既定パス接続の検証記録

コミット `33ca48a8763ab3983f5e7f0fded88ac7ee4c58be` の CI [49051175641](https://github.com/hglasswater-boop/sync-strata/actions/runs/49051175641) は completed / success。利用者実機・配布切替は未検証。

### 移植単位: プロセス生成時刻の取得とランチャー接続

Issues無効のためPR #1で追跡。oscompat.proc_created(pid) の読み取り専用観測をRustへ移す。Linuxは /proc/PID/stat の最後の閉じ括弧以降をASCII空白で分割し、第22フィールドのstarttime（clock ticks）を読む。名前の空白・閉じ括弧・非UTF-8を許容。Z/X、欠落・不正フィールド、取得不能はNone。Windowsは OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE)、GetProcessTimes、WaitForSingleObject(0) を使い、FILETIMEの64bit値を返す。実行中（WAIT_TIMEOUT）以外、API失敗ならNone。旧実装よりSYNCHRONIZE権限を追加するため取得不能になる場合がある。終了時刻は実行中未定義のため参照せず、終了コード259との混同も避ける。ハンドルは必ず閉じる。PID 0はNone。PID再利用対策の照合値の単位を変えず、観測自体は将来のPID再利用を防止しない。

proc-created-v1 PID はヘッダーとu64十進値1行、または unknown 1行。引数不正は非ゼロ終了。既存の SYNC_NATIVE_EXE 明示経路を使い、正常なunknownはNone、起動/形式異常は旧Pythonへ戻す。Pythonの通常の正のu32整数PIDのみ委譲し、その他の入力は従来経路を維持する。参照stat fixture、実子プロセスの生成時刻の一致と終了後の観測、異常応答のテストを追加する。プロセス一覧・終了処理のRust移植、安全な終了ハンドル保持は別単位とし、今回は終了操作を追加しない。

エンジンの権限再確認: 上流 hiruhiru2005/sync-strata-engine は公開・allow_forking=true・push=false、所有者側 hglasswater-boop/sync-strata-engine の取得は404。接続にはfork作成操作がないため、ユーザーがGitHubでフォークを作成しアクセスを許可する必要がある。アプリ側の作業は独立して継続する。

### プロセス生成時刻接続の検証記録

コミット `1dbbb417447e97e125317bf32b9184b49d892368` の CI [49082666837](https://github.com/hglasswater-boop/sync-strata/actions/runs/49082666837) は completed / success。利用者実機と配布切替は未検証。

### 移植単位: 親子プロセス一覧の取得とランチャー接続

Issues無効のためPR #1で追跡。oscompat.proc_pairs() をRustへ接続する。Linuxは /proc のASCII十進PIDディレクトリを列挙し、statの最後の閉じ括弧以降からstateに続くppid（第4フィールド）を読む。commは非UTF-8も許容。ゾンビも旧実装同様に一覧に含め、個別の読み取り失敗・不正行は省略、ディレクトリ列挙失敗は観測不能。Windowsは CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)、Process32FirstW/NextW のPROCESSENTRY32Wを用い、INVALID_HANDLE_VALUEとERROR_NO_MORE_FILESを区別し、ハンドルを必ず閉じる。PID 0・親PID 0も旧実装同様に受理する。順序はOS列挙順で保証しない。瞬間観測であり終了やPID再利用への安全性は保証しない。

proc-pairs-v1 は引数なし、ヘッダーに続き各行にPID、TAB、親PID（ともにu32十進値）。空一覧はヘッダーのみ、観測不能・余分な引数は非ゼロ終了。既存のSYNC_NATIVE_EXE明示方式で5秒timeout、異常応答は旧Pythonへ戻す。statの解析は既存の生成時刻解析と共有。参照fixture、実子の親PID照合、異常応答と空一覧をテストする。終了操作は別単位で扱う。

### 親子プロセス一覧接続の検証記録

コミット `d04bd38c55cc233d1f3170e86fde9e5a38a9a58d` の CI [49083101708](https://github.com/hglasswater-boop/sync-strata/actions/runs/49083101708) は completed / success。利用者実機・配布切替は未検証。

### 移植単位: 生成時刻照合付きプロセス終了

Issues無効のためPR #1で追跡。sync_home.py の stop/stop_tree から記録済み生成時刻を渡し、OS.terminate(pid, expected_created) を使用する。Rust側の terminate_checked はPID 0、PID 1、呼出プロセス自身を拒否する。Windowsは対象プロセスハンドルにQUERY_LIMITED_INFORMATION/SYNCHRONIZE/TERMINATE権限を要求し、同じハンドルで生成時刻・稼働を照合後、TerminateProcess(1) と最大4秒の終了確認を実行する。既存の生成時刻取得とハンドル処理を共通化する。Linux x86_64/aarch64 (64bit) はpidfd_open(434)で対象を固定し、生成時刻を照合後、pidfd_send_signal(424)でSIGTERM、最大3秒のpoll後に必要ならSIGKILL、最大1秒のpollで終了を確認する。pidfd非対応カーネル・アーキテクチャ・権限不足・照合不一致・観測不能はfalse。PID番号によるkillへの戻りは禁止。Linuxの生成時刻は旧来のtick精度であり、取得前の同一tickでのPID再利用まで完全識別するものではない。対象固定後に別PIDインスタンスへ信号を送らない。生存確認・終了確認を区別し、期限内に終了確認できない場合はfalse。

proc-terminate-v1 PID CREATED はヘッダーと0/1の1行、引数不正は非ゼロ終了。既存のSYNC_NATIVE_EXE明示時は保存済み時刻必須、応答不正・タイムアウト・旧バイナリ・未対応もfalseを返し、破壊的操作を再試行しない。未指定時のみ旧Python経路を維持し、記録済み時刻を再照合する（旧経路のPID再利用競合は完全には解消されない）。既存 stop の記録消去挙動は本単位で変更しない。実子のみを使う互換テストで誤時刻拒否、正常終了、終了済み拒否とプロトコル異常時のfail-closedを確認する。実機・配布・旧経路廃止・Job単位のワーカー終了は別途検証。

### 終了処理接続の検証記録

コミット `90926164defc46275d3e32919e2657888632b352` の CI [49120748513](https://github.com/hglasswater-boop/sync-strata/actions/runs/49120748513) は completed / success。実機・配布切替は未検証。

### 移植単位: ファイルアクセス権設定

Issues無効のためPR #1で追跡。restrict-v1 PATH は既存restrictの操作をRustへ移す。Unixでは既存のディレクトリ0700、その他0600を維持し、シンボリックリンクの扱いも従来通り対象を追う。Windowsでは既存のUSERNAMEとicacls引数を維持し、shellを介さず実行、終了コードを確認する。既存の明示ACLを全て除去する仕様ではない。USERNAME欠落・操作失敗は0、成功は1。明示されたネイティブ経路では異常時も再実行せずOSErrorを通知する（従来の失敗黙殺からの意図的変更）。未指定時は旧経路を維持。パスはOS文字列で渡す。Unixの実ファイル・ディレクトリの権限比較、Windowsの引数生成、異常応答をテストする。Windows ACL実機検証とブラウザー起動は後続。

### ファイルアクセス権設定の検証記録

コミット `1c0a413c3771686ec1d7dfe501c13a8a7889ed1d` の CI [49141880601](https://github.com/hglasswater-boop/sync-strata/actions/runs/49141880601) は completed / success。Windows ACL実機・配布切替は未検証。

### 移植単位: ブラウザー起動

Issues無効のためPR #1で追跡。open-url-v1 URL はHTTP/HTTPSの非空URLのみ受理し、WindowsではShellExecuteWのopen、Linuxではxdg-openをshellなしで起動する。Linuxでは標準入出力をnullにし、新規セッションで起動する。起動要求の成功のみを1、失敗を0として返す。ブラウザー表示完了は保証しない。SYNC_NATIVE_EXE明示時は異常応答もOSErrorとし、二重起動を避けるため旧経路へ戻さない。未指定時は既存動作を保持。Linuxの偽xdg-openで引数保持を確認し、Windowsの実ブラウザー起動は実機検証とする。
