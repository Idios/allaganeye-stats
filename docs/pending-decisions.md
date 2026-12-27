# ユーザー判断待ち事項・決定ログ

> 最終更新: 2026-12-27
> 運用ルール: 自律開発中にユーザー確認・承認が必要となる判断事項を管理する。ユーザー回答に基づき設計・実装へ反映済みの項目はステータスを更新する。

## 判断ログ一覧

### DEC-01（Phase 1 / #1）: 砕氷戦（`shatter`）の与ダメージ列と `damageToPlayers` / `damageToObjects` 構成
- **ステータス**: **方針確定・反映済み**
- **ユーザー判断**: 合成の `totalDamage` 列は設けず、統計サイト側と同様に `damageToPlayers`（与ダメージ）と `damageToObjects`（オブジェクト与ダメージ）を別々にそのまま採取・管理する。
- **反映内容**: 設計書（`02`, `04`, `05`, `09`）、Rust 全クレート（`core`, `storage`, `api`）、SQLite スキーマ、および React GUI から `totalDamage` / `total_damage` を削除し、砕氷戦は `対人与ダメージ量`→`damageToPlayers` / `対物与ダメージ量`→`damageToObjects`、他4ルールは `総与ダメージ量`→`damageToPlayers` / `damageToObjects=null` とする構成へ統一済み。

### DEC-02（Phase 1 / #1）: リザルト画面上の `経過時間 MM:SS` による試合時間取得
- **ステータス**: **承認済み（OK）**
- **確定方針**: リザルト画面右上の `経過時間 MM:SS` を優先採用し、取得不可時のみスコアバー計測または `null` とする。

### DEC-03（Phase 1 / #1）: 未観測画面サンプル（3UIテーマ内訳・他4ルール内訳・DRAW・72人全スクロール）の扱い
- **ステータス**: **承認済み（実プレイ採取＋フィードバックで進行）**
- **確定方針**: 今夜からの実プレイでデバッグ版を用いて採取・検証し、結果に応じてフィードバック反映する。

### DEC-04（Phase 1 / #1）: Gate 1（要件定義書 `docs/02-requirements.md`）承認
- **ステータス**: **実プレイテスト通過・最終承認待ち（v0.1.0 リリース判定可）**
- **検証根拠**: 実機 4K 200% HDR プレイで `Full + Verified + 本番送信（sent）` 2 試合（`01MAVN0W17MNA98X5TDX0HQ814`: 72 人 / `01MAVR3DGYPRTZACHKYH2P30X4`: 71 人）を確認済み。

### DEC-05（Phase 2 / #2）: 実機FF14＋OBS Studio同時稼働テスト
- **ステータス**: **実機テスト通過（DXGI DDA 4K 200% HDR 動作確認済み）**
- **補足**: OBS 併用で不具合が出た場合は設定画面／警告バナーから WGC へ切替可能。

### DEC-06（Phase 2 / #3）: ハイブリッド認識方式および Gate 2（技術スタック）承認
- **ステータス**: **実プレイテスト通過・最終承認待ち（v0.1.0 リリース判定可）**
- **検証根拠**: 純 Rust＋Tauri 2＋WinRT OCR ハイブリッド構成で 4K 1 フレーム解析中央値 `105.5 ms`、全 21 ジョブ識別・3 陣営内訳完全検算を確認済み。

### DEC-07（Phase 3 / #5, #17）: 統計サイトAPI v1 確定契約の反映
- **ステータス**: **確定・反映済み**
- **反映内容**: 公開APIベースURL（`https://flstats-api.allaganeye.cc`）、未認証公開統計参照（`GET /api/snapshot` / `GET /api/filters`）、認証付き互換性確認（`GET /api/version`）、Lodestone 認証（`POST /api/auth/{challenge,verify,revoke}`）、匿名戦績送信（`POST /api/ingest`・26文字ULID・厳格許可リストスキーマ）へ、`docs/05-api-interface.md`・`docs/08-system-test-spec.md`・Rust 全クレート・ローカルモック・GUI を統一済み。

### DEC-08（Phase 3 / #6, #7）: `https://log.allaganeye.cc` のドメイン確定・静的サイト構成と Gate 3 承認
- **ステータス**: **ドメイン・静的サイト構成確定・検証済み（Gate 3 最終承認可）**
- **ユーザー判断**:
  1. 配布・マニュアルサイトのドメインは `https://stats.allaganeye.to` ではなく **`https://log.allaganeye.cc`** とする（`flstats.allaganeye.cc` と見分けやすくするため）。
  2. 配布・マニュアルページに動的要素は不要であり、Node.js を前提とする必要はない。
- **反映内容**: 全ドキュメントの配布URLを `https://log.allaganeye.cc` へ統一し、`docs/07-distribution-and-manual-design.md` を **Node.js・ビルドステップ不要の純粋な静的 HTML + CSS** 構成へ更新済み。

### DEC-09（Phase 4 / #8）: 詳細設計書・品質ツール基盤・Gate 4 承認
- **ステータス**: **実プレイテスト反映済み・最終承認可**

### DEC-10（Phase 5〜6A / #9〜#13）: Gate 5・Phase 6A 完了およびコミット/実API移行判断
- **ステータス**: **Phase 6A/6B 実機＋本番 API 送信確認完了（コミット・公開はユーザー指示待ち）**
- **検証根拠**: 本番 `POST /api/ingest` へ `01MAVN0W17MNA98X5TDX0HQ814`（72 人）・`01MAVR3DGYPRTZACHKYH2P30X4`（71 人）を送信し、ともに `status = sent`・警告 0 件を確認済み。

### DEC-11（UIレビュー反映）: プライバシーマスク廃止（自キャラ名・ワールド名・Lodestone ID 非表示）と v2 サブキャラ対応
- **ステータス**: **方針確定・反映済み**
- **ユーザー判断**:
  1. 自キャラクター名・ホームワールド名・Lodestone ID をそもそも画面に表示しないため、プライバシーマスク機能は不要（廃止）。
  2. サブキャラクターでも本ツールを使うユースケースを **v2 以降（`0.2.0`〜）のサポート機能候補** として記録する。
  3. UI 文言から操作に無関係な仕様説明・黄色枠説明を削除し、Lodestone ID 取得手順を明記、ボタン改行位置を整形する。
- **反映内容**: `01-development-plan.md`, `02-requirements.md`, `06-ui-design.md`, `08-system-test-spec.md`, `src/App.tsx`, `src/styles.css`, `src/App.test.tsx` へ反映済み。

### DEC-12（実プレイテスト中の要望）: リザルト画面スクリーンショットの任意保存機能（既定 OFF）
- **ステータス**: **方針確定・実装・実機確認済み**
- **ユーザー判断**:
  1. v1（`0.1.0`）のユーザー向け設定機能（**既定 OFF**）として追加し、`AGENTS.md` ルール 5・設計書・プライバシー方針を改定する。
  2. リザルトウィンドウ領域をそのまま PNG 保存する（1試合につきメインリザルト 1 枚＋`i` 内訳モーダル表示時 1 枚）。
  3. ツール同階層の `screenshots/` フォルダへ保存し、設定画面で ON/OFF 切替・フォルダ開放、試合詳細画面から該当試合の保存先フォルダを開けるようにする（配信映り込み防止のためアプリ画面内に生画像は埋め込まない）。
- **反映内容**: `AGENTS.md`, `02-requirements.md`, `03-architecture.md`, `04-data-model.md`, `06-ui-design.md`, `07-distribution-and-manual-design.md`, `08-system-test-spec.md`, `09-detailed-design.md`, `.gitignore`, `scripts/package-portable.ps1`, `crates/storage`, `src-tauri`, `src/`, `site/`, `packaging/README.txt` へ反映。
