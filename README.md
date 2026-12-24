# AllaganEye Stats (OCR Collector)

FF14フロントラインのゲームリザルト画面をOCR等で読み取り、自分の過去戦績を記録・閲覧・分析するWindows向けツール（プログラム名: `allaganeye-stats`）です。

**戦績データを送信しない場合でも、公開統計と自分の戦績を比較できます。** 希望するユーザーは、Lodestone簡易認証のうえで匿名化された試合戦績を [FF14 フロントライン統計サイト](https://flstats.allaganeye.cc) へ送信できます（v1 の送信対象は日本DCのみ、将来他DCにも対応予定）。

> 配布・マニュアルサイト（予定）: `https://stats.allaganeye.to`

## 主な特徴（v1 `0.1.0` 計画）

- **画面読み取りのみ・非侵入設計**: ゲームプロセス干渉・自動操作・ゲーム中の前面化・オーバーレイ表示を一切行わず、非昇格実行・Portable ZIP配布を前提とします。
- **2段階収集**: リザルト表示だけで自キャラ戦績を自動保存するLite収集と、スクロール＋チーム戦績確認で全参加者を補完するFull収集に対応します。
- **全4UIテーマ対応**: FF14公式の全UIテーマ（ダーク / ライト / クラシック / クリアブルー）をv1でサポートします。
- **改ざん抑止・自動検算ガード**: 録画/スクショのオフライン取込や読み取り値の手動修正はサポートしません。自動検算・連続性検証を通過したデータのみを統計サイトへ送信し、未通過データは警告付きでローカルにのみ記録します。
- **プライバシー配慮**: 他プレイヤーのキャラクター名・ワールド名はローカルDBにも統計サイトにも保存しません。リリース版は生スクリーンショットをディスクに保存しません。
- **送信不要の全体統計比較**: 未認証・送信OFFの状態でも、[FF14 フロントライン統計サイト](https://flstats.allaganeye.cc) の公開集計と自分の戦績を比較できます。

## ドキュメント

- [エージェント向け入口 (`AGENTS.md`)](AGENTS.md)
- [ドキュメント一覧 (`docs/README.md`)](docs/README.md)
- [開発計画書 (`docs/01-development-plan.md`)](docs/01-development-plan.md) — v1ウォーターフォール開発計画・バージョニング・デバッグ採取方針・リスク管理
- [技術調査・設計検討メモ (`docs/tech-notes/01-feasibility-and-design-notes.md`)](docs/tech-notes/01-feasibility-and-design-notes.md) — フィージビリティ評価・ゼロベース技術選定・キャプチャAPI競合分析・認証連携検討

## 関連リンク

- [Allagan Eye](https://github.com/Idios/kobutachan-allaganeye) — FF14 フロントライン録画の自動分割ツール
- [FF14 フロントライン統計サイト](https://flstats.allaganeye.cc)
