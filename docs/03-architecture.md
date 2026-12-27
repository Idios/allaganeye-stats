# AllaganEye Stats 基本設計書: システム構成（Architecture）

> ステータス: 有効（Phase 3 / Issue #4 成果物）
> 最終更新: 2026-12-24
> 対象バージョン: v1（`0.1.0`）
> 上位文書: [`02-requirements.md`](02-requirements.md), [`tech-notes/03-recognition-spike-and-stack-decision.md`](tech-notes/03-recognition-spike-and-stack-decision.md)

## 1. システム全体構成

`allaganeye-stats` は、**OpenCV を使用しない純Rustコア**と **Tauri 2 + React + TypeScript デスクトップGUI** で構成する Windows 64-bit 向けスタンドアロンアプリケーション（Portable ZIP・非昇格実行）である。

```mermaid
flowchart LR
    subgraph UI["React + TypeScript (Tauri WebView2 通常ウィンドウ)"]
        Dash["ダッシュボード / 戦績一覧 / 詳細"]
        Compare["送信不要の全体統計比較"]
        Settings["設定 / Lodestone認証ウィザード / プライバシーマスク"]
        DebugUI["[DEBUG] 採取ZIP出力 (debugビルド限定)"]
    end

    subgraph Tauri["Tauri 2 Backend (src-tauri)"]
        Cmd["IPC Commands / Events"]
        Mon["監視ランタイム (適応的ポーリング)"]
        SM["2段階収集ステートマシン (Lite / Full)"]
        Store["SQLite 永続化 & 設定ファイル管理"]
        Sync["API連携 / Outbox / 公開統計キャッシュ"]
        DbgMod["デバッグ採取モジュール (cfg debug_capture限定)"]
    end

    subgraph Core["allaganeye-core (UI/OS非依存 純Rustクレート)"]
        Det["ウィンドウ/表/スクロールバー検出 & 4テーマ正規化"]
        Rec["アイコンNCC / 数字NCC / OCRテキスト統合"]
        Stitch["オンメモリ名寄せ & 多数決 & 連続性検証"]
        Val["数学的自動検算 & 匿名化変換"]
    end

    subgraph Win["allaganeye-capture (Windows API層)"]
        Trait["ScreenCaptureProvider トレイト"]
        DDA["DXGI Desktop Duplication (既定)"]
        WGC["Windows.Graphics.Capture (切替)"]
        WinOCR["Windows.Media.Ocr (ja) アダプタ"]
    end

    UI <--> Cmd
    Cmd <--> Mon
    Cmd <--> Store
    Cmd <--> Sync
    Cmd -.-> DbgMod
    Mon --> Trait
    Trait --> DDA
    Trait --> WGC
    Mon --> Det
    Det --> Rec
    WinOCR --> Rec
    Rec --> Stitch
    Stitch --> Val
    Val --> SM
    SM --> Store
    SM --> Sync
    SM -.-> DbgMod
```

## 2. Cargo ワークスペース・モジュール責務分離

テスト容易性・ビルド分離・マルチPC再現性を高めるため、Rust 側を複数クレートの Cargo ワークスペースで構成する。

| クレート / ディレクトリ | 責務 | 依存制約 |
| --- | --- | --- |
| `crates/core` (`allaganeye-core`) | 画像前処理、4UIテーマ極性正規化、リザルト枠/列/スクロールバー検出、21ジョブ/3GC/数字NCC、オンメモリ名寄せ、複数フレーム多数決、スクロール連続性検証、数学的自動検算、匿名化変換、試合フィンガープリント算出 | **OS非依存・GUI非依存・DB非依存・OpenCV不使用**。テキストOCR入力はトレイト（`TextOcrProvider`）で抽象化し、単体テスト・評価回帰テストを高速実行可能にする |
| `crates/capture` (`allaganeye-capture`) | `ScreenCaptureProvider` トレイト、DXGI DDA 実装、WGC フォールバック実装、FF14ウィンドウ矩形取得（非干渉の `EnumWindows` / `DwmGetWindowAttribute` のみ）、`Windows.Media.Ocr (ja)` アダプタ | Windows API（`windows` crate）をここに局所化。ゲームプロセスへの `OpenProcess` / メモリ参照 / 入力送信は一切含めない |
| `crates/storage` (`allaganeye-storage`) | SQLite スキーマ・マイグレーション、試合/チーム/匿名プレイヤー/タグ/メモ/Outbox/公開統計キャッシュの永続化、ツール同階層 `config/` の読み書き | 他プレイヤーのキャラクター名・ワールド名を受け取る型やカラムを構造上持たない |
| `crates/api` (`allaganeye-api`) | 統計サイトAPIクライアント（HTTPS必須・gzip・Bearer認証・互換性426・公開統計ETagキャッシュ・Lodestone認証/再認証/失効）、Outboxワーカー、開発/テスト用ローカルモックAPIサーバー | 本番URLは HTTPS 以外を拒否（`127.0.0.1` / `localhost` は開発モックのみ明示フラグで許可） |
| `crates/debug_capture` (`allaganeye-debug-capture`) | 開発者実機評価用の1試合1フォルダ採取（`meta.json`, `frames/`, `ocr_trace.jsonl`, `validation.json`, `perf.jsonl`）およびトークン除外ZIP出力 | **`src-tauri` からは `#[cfg(feature = "debug-capture")]` でのみリンク**。リリースビルドではコンパイル対象から完全除外する |
| `src-tauri` | Tauri 2 エントリポイント、監視ループ、2段階収集ステートマシン統合、IPCコマンド公開 | TopMost・強制前面化・オーバーレイウィンドウ生成を一切実装しない |
| `src/`（フロントエンド） | React 19 + TypeScript + Vite による通常ウィンドウGUI（ダッシュボード、一覧、詳細、送信不要の全体統計比較、設定、認証ウィザード） | 手動修正UI・オフライン動画/画像インポートUIを一切実装しない |

## 3. 画面キャプチャ抽象化と適応的ポーリング

### 3.1 `ScreenCaptureProvider` トレイト

- `capture_window_frame(&mut self) -> Result<Option<CapturedFrame>, CaptureError>`
- **DXGI Desktop Duplication（既定）**:
  - FF14ウィンドウ（クラス名 `FFXIVGAME` 等、タイトル `FINAL FANTASY XIV`）が存在するモニター出力を特定し、`IDXGIOutputDuplication` でデスクトップフレームを取得後、クライアント領域へクロップする。
  - `DXGI_ERROR_WAIT_TIMEOUT`（画面変化なし）は正常な `Ok(None)` として扱う。
  - `DXGI_ERROR_ACCESS_LOST`（画面ロック・解像度切替等）時は自動で出力複製を再初期化する。
  - **DXGI 異常・黒画面の自動検知と WGC 切替ガイド**: 初期化/取得エラーが連続発生した場合、または 5 連続フレーム（約 7.5 秒間、ゾーン移動の短い暗転を誤検知しない閾値）にわたり画面全体が真っ黒（サンプリング画素の 99% 以上が `max(R,G,B) <= 4`）な場合、`CaptureAdvisory` を自動発行し、UI 上部バナーからワンクリックで WGC へ切り替えて採取を再開できる導線を提供する。
  - **4段階エラー分類・自動復帰ポリシー（Tier 0〜Tier 3）**:
    - **Tier 0（正常待機）**: FF14 未起動・最小化・画面変化なし（`WAIT_TIMEOUT`）・ロード暗転（5 連続未満）。エラー・警告なしで通常ポーリング継続。
    - **Tier 1（一時的 OS/内部異常）**: 画面ロック・スリープ・UAC・Ctrl+Alt+Del（`E_ACCESSDENIED 0x80070005` / `DXGI_ERROR_SESSION_DISCONNECTED`）、HDR/解像度切替・モニター省電力・GPU リセット（`ACCESS_LOST` / `MODE_CHANGE_IN_PROGRESS` / `NOT_CURRENTLY_AVAILABLE` / `DEVICE_REMOVED` / `DEVICE_RESET`）。`last_error` も警告バナーも表示せず、指数バックオフ（`1s → 2s → 5s` 上限）で静かに再初期化・復帰する（起動直後の一時失敗でも監視スレッドを終了させない）。
    - **Tier 2（持続的異常・要ユーザー対処）**: 非一時エラーが 10 秒以上継続（または黒フレーム 5 連続以上）した場合のみ、対処ボタン付き上部警告バナーを表示（生の HRESULT 文字列は一般 UI に出さない）。正常フレームまたは正常タイムアウト取得時に該当バナーを自動クリアする（自己治癒）。
    - **Tier 3（ユーザー明示操作エラー・永続保存失敗）**: SQLite 保存失敗（`last_error` スロットで独立保持し、キャプチャ復帰では消去しない）、Lodestone 認証入力/検証失敗、フォルダ開放失敗等は即時に日本語メッセージで通知し、次回成功時に自動クリアする。
- **Windows.Graphics.Capture（切替フォールバック）**:
  - 設定ファイル `config/settings.json` の `captureMode = "wgc"` で切替可能。ウィンドウ単体取得により他ウィンドウ被りに強いが、アンパック配布のため黄色枠が表示されることを設定画面に明記する。

### 3.2 適応的ポーリングと試合時間計測

| 監視状態 | ポーリング間隔 | 実行する軽量処理 |
| --- | --- | --- |
| `Idle`（FF14未起動 / FL外） | `1000〜2000 ms`（0.5〜1 fps） | ウィンドウ存在確認＋スコアバー（3GC紋章領域）またはリザルト枠の軽量プローブ（`< 1 ms`） |
| `InMatch`（試合中） | `1000 ms`（1 fps） | スコアバー維持確認・開始時刻記録・リザルト出現プローブ |
| `ResultDetected` / `FullCollecting` | `100〜200 ms`（5〜10 fps） | リザルト解析（`30〜55 ms`）、スクロールバー位置追跡、行抽出、多数決統合、`内訳項目` モーダル監視（処理時間を差し引いた残余時間のみ待機するケイデンス制御 `polling_interval().saturating_sub(elapsed)` で高解像度環境でも取り込み周期を維持） |

- **試合時間（`durationSec`）の決定優先順位**:
  1. リザルト画面右上の `経過時間 MM:SS` の多数決確定値（途中起動時でも正確に取得可能）
  2. スコアバー検知による `endedAt - startedAt`（試合開始から監視していた場合のクロスチェック・フォールバック）
  3. いずれも未確定の場合は `null`（推測で埋めない）

## 4. 2段階収集ステートマシン（Lite / Full）

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> InMatch: "スコアバー検知 (startedAt記録)"
    Idle --> ResultDetected: "途中起動でリザルト直接検知"
    InMatch --> ResultDetected: "リザルトウィンドウ検知 (endedAt記録)"
    ResultDetected --> LiteSaved: "Row 0(自キャラ) + 3GCスコア + ルール確定 -> ローカルLite保存"
    LiteSaved --> FullCollecting: "スクロール移動 または 内訳項目モーダル検知"
    FullCollecting --> Validating: "リザルト閉鎖 または タイムアウト(120秒)"
    LiteSaved --> Idle: "追加操作なしでリザルト閉鎖 (Liteのまま終了)"
    Validating --> Completed: "連続性検証 OK AND 数学的検算 OK"
    Validating --> SavedWithWarning: "連続性 NG または 検算 NG または 内訳未取得"
    Completed --> Idle: "匿名化Full保存 (送信ON+認証済ならOutbox投入)"
    SavedWithWarning --> Idle: "警告理由付きローカル保存のみ (Outboxへ投入しない)"
```

### 4.1 順序非依存の収集と重畳（オクルージョン）耐性

- **チーム戦績先開き対応**: リザルト直後にユーザーが先に `i` ボタン（`内訳項目`）を開き、その後でスクロールした場合でも、`FullCollecting` 状態でモーダル観測とテーブル観測を独立して蓄積する。
- **一過性重畳・短時間未検出の耐性**: `LIGHT PARTY`・`SERIES LEVEL UP!`・`MIP推薦`・`退出確認ダイアログ` によるセル輝度異常や信頼度低下が検出された行・フレームは、該当セルの票のみ棄却し他フレームの多数決で復元する。リザルト未検出になっても「連続3フレーム以上」**かつ**「最終観測から 4 秒以上経過」するまで試合セッションを終了確定せず、短時間のダイアログ表示やフォーカス切替による 1 試合の分裂を防止する。
- **ソート変更・3GCタブ切替対応**: 全観測行をオンメモリマップ `HashMap<PlayerRowKey, RowAccumulator>` へ順序非依存で統合する。3GC個別タブ使用時はタブ種別（`All` / `Maelstrom` / `Adder` / `Flames`）ごとに連続性チェーンを追跡する。

## 5. リリースビルド / デバッグビルド分離境界

| 観点 | リリースビルド（既定 feature なし） | デバッグビルド（`--features debug-capture`） |
| --- | --- | --- |
| 開発用デバッグ採取（`debug_captures/`） | **`#[cfg(feature = "debug-capture")]` によりコンパイル時完全除外（バイナリに存在しない）** | `debug_captures/<match_id>/frames/` へ保存可能 |
| ユーザー向けスクリーンショット保存（`screenshots/`） | 既定 OFF（`saveResultScreenshots = false`）。ON 時のみ 1 試合最大 2 枚（メイン 1＋内訳 1）をローカル保存・非送信 | 同左（`debug_captures/` とは完全分離） |
| ウィンドウタイトル / UIバッジ | `AllaganEye Stats` | `[DEBUG] AllaganEye Stats` ＋ 採取ZIP出力ボタン表示 |
| API送信先既定値 | `https://flstats.allaganeye.cc`（HTTPS強制） | ローカルモック `http://127.0.0.1:...` または明示指定先 |
| ログ出力 | エラー・状態遷移サマリーのみ（キャラ名・トークン除外） | 構造化OCRトレース・検算詳細・性能メトリクス出力（トークン除外） |

## 6. 非侵入・改ざん抑止のアーキテクチャ保証

- **プロセス非干渉**: Windows API 依存は描画出力取得（DXGI/WGC）、ウィンドウ位置確認（`GetWindowRect`）、WinRT OCR に限定し、プロセス操作API・入力エミュレーションAPI（`SendInput` 等）をクレート依存に含めない。
- **非前面化・非オーバーレイ**: `tauri.conf.json` で `alwaysOnTop: false`、`transparent: false`、`decorations: true` を固定し、バックグラウンドから `set_focus()` / `set_always_on_top(true)` を呼ぶコードを一切置かない。
- **改ざん抑止**: ユーザー向け IPC コマンドには「試合データ数値の上書き更新」および「ローカル画像/動画ファイルからの試合取り込み」を一切公開しない。
