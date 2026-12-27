# AllaganEye Stats (OCR Collector) ドキュメント

本ディレクトリは、`AllaganEye Stats (OCR Collector)`（プログラム名: `allaganeye-stats`）の計画・設計・技術検討記録を管理します。

エージェント・開発者の作業ルールはルートの [`../AGENTS.md`](../AGENTS.md) を参照してください。

## ドキュメント一覧

| ファイル | 位置づけ | ステータス | 概要 |
| --- | --- | --- | --- |
| [`../AGENTS.md`](../AGENTS.md) | エージェント入口 | 有効 | 参照先マップ、絶対遵守ルール、マルチPC引き継ぎルール |
| [`01-development-plan.md`](01-development-plan.md) | 開発計画（正本） | 有効 | v1ウォーターフォール開発計画、スコープ、バージョニング、デバッグ採取方針、リスク管理 |
| [`tech-notes/01-feasibility-and-design-notes.md`](tech-notes/01-feasibility-and-design-notes.md) | 技術メモ | 有効 | フィージビリティ評価、ゼロベース技術選定、キャプチャAPI競合分析、認識/検証/認証の検討記録 |
| [`tech-notes/02-capture-api-and-dataset-report.md`](tech-notes/02-capture-api-and-dataset-report.md) | 技術検証レポート | 有効 | Phase 2 ローカル評価データセット構成、DXGI DDA実測、WGCフォールバック・OBS併用方針 |
| [`tech-notes/03-recognition-spike-and-stack-decision.md`](tech-notes/03-recognition-spike-and-stack-decision.md) | 技術検証レポート | 有効 | Phase 2 純Rust認識・WinRT OCR比較実測、技術スタック（Rust+Tauri 2+React）および開発ツール確定 |
| [`tech-notes/04-phase6a-mock-and-audit-report.md`](tech-notes/04-phase6a-mock-and-audit-report.md) | テスト・監査レポート | 有効 | Phase 6A モック結合システムテスト・プライバシー/改ざん抑止/公開情報監査結果および実機残作業 |
| [`tech-notes/05-phase6b-live-api-verification.md`](tech-notes/05-phase6b-live-api-verification.md) | 実API疎通レポート | 有効 | Phase 6B 公開統計 API（`https://flstats-api.allaganeye.cc`）読み取り・ETag 304・認証互換性チェック実測結果 |
| [`02-requirements.md`](02-requirements.md) | 要件定義書 | 有効 | 機能/非機能要件、ユースケース、全5ルール実動画画面仕様調査結果、非目標・プライバシー基準 |
| [`pending-decisions.md`](pending-decisions.md) | 判断待ちログ | 有効 | 自律開発中に暫定推奨案で進行したユーザー判断・承認待ち事項の一覧 |
| [`03-architecture.md`](03-architecture.md) | 基本設計（構成） | 有効 | システム構成、Cargoワークスペース責務分離、キャプチャ抽象化、2段階収集ステートマシン、ビルド分離 |
| [`04-data-model.md`](04-data-model.md) | 基本設計（データ） | 有効 | ローカルSQLiteスキーマ（他プレイヤー名非保存）、匿名化変換・試合フィンガープリント、同階層設定ファイル |
| [`05-api-interface.md`](05-api-interface.md) | 基本設計（API連携） | 有効 | 統計サイトAPI v1仮契約、Lodestone認証/再認証/日本DC判定、送信不要の全体統計比較（ETag）、Outbox・HTTP 426 |
| [`06-ui-design.md`](06-ui-design.md) | 基本設計（UI/UX） | 有効 | 非侵入通常ウィンドウ設計、ダッシュボード、送信不要の全体統計比較UI、警告付き記録表示、個人識別情報非表示・任意スクリーンショット保存 |
| [`07-distribution-and-manual-design.md`](07-distribution-and-manual-design.md) | 基本設計（配布・マニュアル） | 有効 | `https://log.allaganeye.cc` 配布・マニュアル・デプロイ設計、確実に全リザルトをキャプチャするための使い方ガイド設計 |
| [`08-system-test-spec.md`](08-system-test-spec.md) | システムテスト仕様書 | 有効 | 基本設計と同時作成した機能・マトリクス・境界・OBS併用・ガイド実効性・プライバシー/監査テストケース |
| [`09-detailed-design.md`](09-detailed-design.md) | 詳細設計書 | 有効 | 認識パイプライン、連続性・検算ルール、デバッグ採取仕様、IPC契約、開発ツール設定、エラー体系 |
| [`../site/`](../site/index.html) | 配布・マニュアルサイト | 有効（Phase 7） | Phase 3 の設計に基づき `https://log.allaganeye.cc` 向けに構築した純粋な静的 HTML/CSS サイト本体（SVG 図解含む） |

## ドキュメント運用ルール

1. **正本管理と手戻り**: v1（`0.1.0`）はウォーターフォールモデルで進め、Phase 3 で基本設計と同時に `08-system-test-spec.md` を作成します。Phase 4（詳細設計）・Phase 5（実装）で問題が発生した場合は、必ず Phase 3 の基本設計とシステムテスト仕様書の両方へ手戻りして更新します。v2 以降（`0.2.0`〜）は Feature Driven 開発へ移行します。
2. **設計判断の記録**: 技術選定や設計上のトレードオフ、調査結果は `tech-notes/` に記録し、確定した方針を上位の計画書・設計書へ反映します。
3. **公開範囲・情報管理ルール**: 本リポジトリは一般公開を前提とするため、連携先（`ff14-fl-stats`）の非公開情報・内部実装の詳細は記載しません。公開サイトの仕様および本ツールが必要とする公開APIインタフェース要件のみを記載します。
4. **評価データの取り扱い**: 実機のスクリーンショット・録画動画・デバッグ版採取データは、他プレイヤーのキャラクター名等を含む可能性があるため、Git管理外（ローカル専用ディレクトリ）で管理します。
