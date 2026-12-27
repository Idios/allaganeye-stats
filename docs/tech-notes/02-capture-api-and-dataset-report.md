# Phase 2 技術検証レポート（前半）: 評価データセット整備と画面キャプチャAPI検証

> ステータス: 有効（Phase 2 / Issue #2 成果物）
> 最終更新: 2026-12-24
> 関連文書: [`01-feasibility-and-design-notes.md`](01-feasibility-and-design-notes.md), [`../02-requirements.md`](../02-requirements.md)

## 1. ローカル評価データセット整備結果（Git管理外）

`.gitignore` で厳格に除外されたローカル専用ディレクトリ `local_eval/dataset/` に、実プレイ動画から抽出した全5ルール横断の評価データセットと正解メタデータ（他プレイヤー名を含まない数値・スコア・検算正解JSON）を整備した。

| サンプルID | ルール | 解像度 | 特徴・検証観点 |
| --- | --- | --- | --- |
| `triumph_1080p` | `triumph`（終節戦） | 1920×1080 | 9列構成、標準ソート、先頭固定自キャラ行 |
| `seize_1080p` | `seize`（争奪戦） | 1920×1080 | 10列構成（`拠点占拠回数`）、上限700 |
| `naadam_1080p` | `naadam`（演習戦） | 1920×1080 | 10列構成（`総確保時間` `M:SS`）、上限1400 |
| `naadam_sorted_1080p` | `naadam`（演習戦） | 1920×1080 | `総与ダメージ量` ソート済み（Row 0 と Row 2 の自キャラ重複確認） |
| `secure_occluded_1080p` | `secure`（制圧戦） | 1920×1080 | `LIGHT PARTY` 大型テロップ重畳・イニシャル短縮名表示 |
| `secure_modal_1080p` | `secure`（制圧戦） | 1920×1080 | ダークテーマ `内訳項目` モーダル表示・3チーム完全検算 |
| `shatter_3440x1440` | `shatter`（砕氷戦） | 3440×1440 | `対人与ダメージ量` / `対物与ダメージ量` 2列分割・`MIP推薦` 重畳・別解像度スケール |
| `naadam_3440x1440` | `naadam`（演習戦） | 3440×1440 | 21:9 ワイド画面でのリザルト中央配置・スケール非依存確認 |

- **プライバシー確認**: `local_eval/` は `.gitignore` 除外済みであり、`git status` 上リポジトリへ一切混入しないことを確認した。

## 2. Windows 画面キャプチャAPI実測検証（Rust `windows` crate）

Windows 11（64-bit）実機環境にて、`rustc 1.95.0` ＋ Microsoft 公式 `windows v0.58` crate を用い、非昇格ユーザープロセスで DXGI Desktop Duplication (DDA) を実測検証した。

### 2.1 実測結果（DXGI Desktop Duplication）

| 計測項目 | 実測値 | 評価 |
| --- | --- | --- |
| ビルド要件 | 管理者権限不要、OpenCV不要、MSVC＋`windows` crate のみ | 合格（初回ビルド約16秒、差分約1.8秒） |
| 出力アダプタ初期化（2560×1440） | `153.6 ms` | 合格（起動時1回のみ） |
| `DuplicateOutput` 実行 | **成功（非昇格・黄色枠表示なし）** | 合格（Portable ZIP で黄色枠ゼロ） |
| `AcquireNextFrame` 取得レイテンシ（3回実測） | `4.74 ms`, `2.56 ms`, `4.03 ms`（平均 `3.78 ms`） | 合格（15 fps 目標に対し余裕大） |
| 静止画面タイムアウト挙動 | `DXGI_ERROR_WAIT_TIMEOUT`（正常応答） | 前フレーム再利用または低頻度ポーリングで安全に処理可能 |

### 2.2 キャプチャ方式の採否とフォールバック設計

| 方式 | 位置づけ | 採否理由・注意点 |
| --- | --- | --- |
| **DXGI Desktop Duplication (DDA)** | **既定（第一候補）** | 黄色枠なし・平均 `3.8 ms` の低負荷取得を実測確認。対象ウィンドウ（`FINAL FANTASY XIV`）の矩形領域（`GetWindowRect` / `DwmGetWindowAttribute`）へクロップして処理する。`DXGI_ERROR_ACCESS_LOST`（解像度変更・UAC・画面ロック等）時は自動で `IDXGIOutputDuplication` を再生成して復帰する。 |
| **Windows.Graphics.Capture (WGC)** | **切替フォールバック** | 他ウィンドウがFF14に重なりやすい単一モニター環境や、一部マルチGPU構成でDDAが利用できない場合の切替先として `ScreenCaptureProvider` トレイト配下に実装する。アンパック（Portable ZIP）時はWindows仕様上黄色枠が表示される旨を設定UIとマニュアルに明記する。 |
| **`PrintWindow(PW_RENDERFULLCONTENT)`** | 不採用（必要時のみ将来検討） | DDA＋WGC の2系統で全ユースケースをカバーできるため v1 では実装を簡素化し、同期ストールリスクを避ける。 |

### 2.3 録画ツール（OBS Studio等）併用方針

- **OBS「ゲームキャプチャ」＋ 本ツール「DXGI DDA（既定）」**: 取得経路が分離しており、黄色枠の映り込みも発生しない推奨構成。
- **OBS「画面キャプチャ（DXGI）」併用時**: Windows の同一出力に対する DDA 同時セッション数上限に配慮し、万一 `E_ACCESSDENIED` / セッション上限エラーが発生した場合は WGC フォールバック切替または OBS 側「ゲームキャプチャ」推奨を案内する。
- **実機FF14＋OBS同時長時間負荷計測**: 実ゲーム起動下での OBS 各方式との同時稼働ストレス計測は、Phase 6A（デバッグ版実プレイ評価）の必須受入項目として `docs/08-system-test-spec.md` に組み込む（判断記録: [`../pending-decisions.md`](../pending-decisions.md) DEC-05）。
