# Phase 6B 検証記録: 公開統計 API 実疎通・認証互換性チェック（非プレイ項目）

> 最終更新: 2026-12-27
> 対象エンドポイント: `https://flstats-api.allaganeye.cc`
> 関連文書: [`docs/05-api-interface.md`](../05-api-interface.md), [`docs/08-system-test-spec.md`](../08-system-test-spec.md)
> 目的: 実プレイ送信（`POST /api/ingest`）を除く公開読み取り API・ETag 304・認証フロー・互換性チェック・エラー応答の本番疎通を記録する。

## 1. 検証環境

- クライアントバージョン: `allaganeye-stats/0.1.0`
- 通信方式: HTTPS のみ（`Origin` ヘッダなし）
- テストデータの扱い: 本検証ではダミー戦績データの `POST /api/ingest` 送信は一切実施していない（改ざん抑止・本番統計保護のため、送信検証は実プレイ検算済み Full データのみで行う）。

## 2. 疎通検証結果一覧

| 項目 | エンドポイント / 条件 | 期待結果 | 実測結果 | 判定 |
| --- | --- | --- | --- | --- |
| 公開スナップショット取得（ST-F05） | `GET /api/snapshot`（未認証・`Origin` なし） | `200 OK`、ETag 付与、全 6 スコープ取得 | `200 OK`、`ETag="v1-s20-c04709d0-7.58-7.58-1"`、`currentPatch="7.58"`、全 6 スコープ（`all` 72試合 / `secure` 7試合 / `seize` 20試合 / `shatter` 5試合 / `triumph` 25試合 / `naadam` 15試合）を取得・デシリアライズ成功 | **PASS** |
| 小セル秘匿への耐性（ST-F05） | `GET /api/snapshot` の `shatter` スコープ | サンプル不足ジョブが省略されても UI が安全にフォールバック | `shatter` は 21 ジョブ中 17 ジョブ返却（4 ジョブ省略）。クライアント側の「データ不足」フォールバック対象として正常処理 | **PASS** |
| ETag 条件付き再取得（ST-F05） | `GET /api/snapshot`（`If-None-Match` 付与） | `304 Not Modified` | `304 Not Modified` | **PASS** |
| フィルタ情報取得＋ETag（ST-F05） | `GET /api/filters`（初回 → `If-None-Match`） | `200 OK` → `304 Not Modified` | `200 OK`（`ETag="v1-f-s20-c04709d0-7.58-7.58-1"`）→ `304 Not Modified` | **PASS** |
| 互換性確認（未認証） | `GET /api/version`（`Authorization` なし） | `200 OK`、`ingest` 省略 | `200 OK`、`{"service":"ff14-fl-stats-api","apiVersion":"0.1.0"}`（`ingest` なし） | **PASS** |
| 互換性確認（認証済み・ST-F11） | `GET /api/version`（実認証済み Bearer 付与） | `200 OK`、`ingest` 互換性情報返却 | `200 OK`、`ingest: {"supportedSchemaVersions":[1],"minCollectorVersion":"0.1.0","acceptingUploads":true}` | **PASS** |
| 実 Lodestone 簡易認証（ST-F08） | `POST /api/auth/challenge` → 自己紹介欄貼付 → `POST /api/auth/verify` | 日本 DC 判定・トークン発行・`config/auth.json` 保存 | `region="JP"` で認証成功、`config/auth.json` 保存および `GET /api/version` でのトークン有効性確認済み | **PASS** |
| 不正 Lodestone ID 拒否 | `POST /api/auth/challenge`（先頭 `0` の ID） | `400 INVALID_LODESTONE_ID` | `400`、`{"error":{"code":"INVALID_LODESTONE_ID",...}}` | **PASS** |
| ブラウザ `Origin` 拒否 | `POST /api/auth/challenge`（`Origin` ヘッダ付与） | `403 FORBIDDEN_ORIGIN` | `403`、`{"error":{"code":"FORBIDDEN_ORIGIN",...}}` | **PASS** |
| 実プレイ匿名送信 #1（ST-F02 / ST-F09） | `POST /api/ingest`（`01MAVN0W17MNA98X5TDX0HQ814`・`naadam`・72人・`Full + Verified`） | `200 OK`、`status="sent"`、個人情報非含有 | `upload_outbox.status = sent`（1回目・約 `0.4s` で完了、警告0件、`isSelf`/他者名/メモ非含有） | **PASS** |
| 実プレイ匿名送信 #2（ST-F02 / ST-F09） | `POST /api/ingest`（`01MAVR3DGYPRTZACHKYH2P30X4`・`naadam`・71人・`Full + Verified`） | `200 OK`、`status="sent"`、個人情報非含有 | `upload_outbox.status = sent`（警告0件、重複統合修正後の途中退出あり71人試合） | **PASS** |

## 3. リリースビルド・クリーン環境検証（Phase 7）

- 対象ファイル: `dist-release/allaganeye-stats-v0.1.0-win64-portable.zip`（同梱3点: `allaganeye-stats.exe`, `LICENSE`, `README.txt`）
- サイズ / SHA-256: `5.23 MB（5,486,634 bytes）` / `c2f82bfe1ea45c1114d4f23fc24ac4e1e0f3408f85a420a5f7a4c4ea0a46bb6f`（`site/releases.json`, `site/index.html`, `site/changelog/index.html`, `.sha256` 完全一致、PowerShell 1コマンド確認 `OK (一致)`）
- `debug-capture` 非含有監査（ST-A03）: **PASS**（バイナリ生バイト検査で `export_debug_bundle` / `allaganeye_debug_capture` / `0.1.0-debug` すべて `0` 件）
- クリーン展開・非昇格起動検証（ST-N04）: **PASS**（一時ディレクトリ展開→起動正常・`debug_captures/` 未生成・`screenshots/` PNG `0` 件・生成物 `data/` のみ）
- 静的サイトリンク・公開情報監査（ST-A06）: **PASS**（必須12ファイル・相対リンク切れ0件・連携先非公開識別子0件）

## 4. 外部公開時の残確認項目

- `POST /api/auth/revoke` → 再認証フローの実機確認（任意・モックE2Eは合格済み）
- `git commit` / `git push`・GitHub Release `v0.1.0` 作成・`https://log.allaganeye.cc` デプロイ（ユーザー指示後に実施）
