# AllaganEye Stats 基本設計書: 統計サイトAPI連携契約（API Interface）

> ステータス: 有効（Phase 3 / Issue #5・#17 成果物・v1確定契約）
> 最終更新: 2026-12-24
> 対象バージョン: v1（`0.1.0`）
> 連携先公開サイト: `https://flstats.allaganeye.cc`（API ベースURL: `https://flstats-api.allaganeye.cc`）
> 注記: 本書は `allaganeye-stats` が利用する**公開APIインタフェース確定契約**を定義する。連携先リポジトリの非公開情報・内部実装詳細は一切記載しない。

## 1. 連携基本方針・セキュリティ要件

1. **公開API契約の確定**:
   - 統計サイト側との仕様すり合わせ結果を反映した v1 確定契約を本書および [`08-system-test-spec.md`](08-system-test-spec.md) に定義する（[`pending-decisions.md`](pending-decisions.md) DEC-07）。
2. **通信セキュリティ要件**:
   - 本番ベースURL: **`https://flstats-api.allaganeye.cc`**（**HTTPS 必須**。平文 HTTP への送信はクライアント層で強制拒否する）。
   - 例外: 開発・テスト用ローカルモック（`http://127.0.0.1:<port>` / `http://localhost:<port>`）のみ、明示的なローカルモック設定またはテストビルド時に許可する。
   - 共通リクエストヘッダ: `User-Agent: allaganeye-stats/<version>`, `Accept: application/json`。
   - **非ブラウザクライアント制約**: `POST /api/auth/*` および `POST /api/ingest` には `Origin` ヘッダを付与しない（付与時は `403 FORBIDDEN_ORIGIN` で拒否される）。
   - 認証付きエンドポイント: `Authorization: Bearer <sessionToken>`。
   - 戦績送信エンドポイント: `Content-Type: application/json`, `Content-Encoding: gzip`（gzip圧縮必須、圧縮後・展開後とも **100 KB 以下**）。
3. **共通エラーレスポンス形式**:
   ```json
   {
     "error": {
       "code": "ERROR_CODE",
       "message": "...",
       "details": [{ "path": "...", "reason": "..." }],
       "compatibility": {
         "supportedSchemaVersions": [1],
         "minCollectorVersion": "0.1.0",
         "acceptingUploads": true
       }
     }
   }
   ```

## 2. エンドポイント一覧（v1 確定契約）

| 分類 | Method & Path | 認証 | 用途 |
| --- | --- | --- | --- |
| 公開参照（推奨） | `GET /api/snapshot` | **不要** | 現行パッチ自動取得＋**送信不要の全体統計比較**（全ルール＋filters 1リクエスト一括取得・`ETag` 対応） |
| 公開参照（軽量） | `GET /api/filters` | **不要** | パッチ一覧・ルール一覧のみ軽量取得（`ETag` 対応） |
| 互換性確認 | `GET /api/version` | 送信時必須 | 最小クライアント版・対応スキーマ版・受付可否（`acceptingUploads`）確認 |
| Lodestone認証 | `POST /api/auth/challenge` | 不要 | ワンタイム認証コード発行（有効期限 60 分） |
| Lodestone認証 | `POST /api/auth/verify` | 不要 | Lodestone自己紹介欄照合・日本DC判定・トークン発行（再認証含む） |
| Lodestone認証 | `POST /api/auth/revoke` | 必須 | 連携解除・トークン即時失効 |
| 戦績送信 | `POST /api/ingest` | 必須 | 検算済み匿名Full戦績の送信（gzip・ULID冪等・重複排除） |

## 3. エンドポイント詳細契約

### 3.1 現行パッチ取得・送信不要の全体統計比較（未認証公開API）

**認証状態および送信 ON/OFF にかかわらず**、未認証・`Origin` ヘッダなしの読み取り専用リクエストで取得できる。

#### `GET /api/snapshot`（推奨・1リクエスト完結）
- クエリ: 省略時は現行既定範囲、明示指定時は `?patch=<P>` または `?patchFrom=<F>&patchTo=<T>`。
- Request Header: `If-None-Match: "<cached-etag>"`（キャッシュ存在時）
- Response `304 Not Modified`: ローカルキャッシュを再利用。
- Response `200 OK`（`ETag` および `Cache-Control: public, max-age=60` 付与）:
  - `filters`: `currentPatch`, `defaultPatchRange`, `patches[]`, `rules[]`
  - `statsByScope.{all,secure,seize,shatter,triumph,naadam}`: 各スコープの `totals`, `jobs[]`, `roles[]` 等
- クライアント側の集計・表示仕様:
  - 全体比較画面の `overall` 平均値は、`statsByScope[rule].roles` のサンプル数（`samples`）による重み付き平均からクライアント側で算出する。
  - 公開スナップショットは **1 時間ごと（毎時 0 分）** に更新されるため、試合送信から公開統計への反映には最大約 60 分の遅延がある。
  - 少数セル抑制によりサンプル数不足のジョブ行・ロール行が `jobs[]` / `roles[]` から省略される場合がある。対象行が存在しない場合もエラーとせず「データ不足」として安全に表示する。
  - 取得頻度はアプリ起動時および試合終了後等に限定し、高頻度ポーリングを行わない。`429 RATE_LIMITED` 時は `Retry-After` ヘッダに従って待機する。

#### `GET /api/filters`（軽量版）
- `GET /api/snapshot` の `filters` 部分のみを返す軽量エンドポイント（`ETag` / `If-None-Match` 対応）。

### 3.2 クライアント互換性確認（`GET /api/version`）

**認証済み・送信 ON 時のみ**、戦績送信前に `Authorization: Bearer <sessionToken>` を付与して呼び出す（未認証・送信 OFF のユーザーは呼び出さない）。

- **Response `200 OK`**:
```json
{
  "service": "ff14-fl-stats-api",
  "apiVersion": "0.1.0",
  "ingest": {
    "supportedSchemaVersions": [1],
    "minCollectorVersion": "0.1.0",
    "acceptingUploads": true
  }
}
```
- クライアント挙動:
  - `ingest` フィールドが欠落している場合はトークン無効・失効とみなし、送信せず再認証を案内する。
  - 自バージョンが `ingest.minCollectorVersion` 未満、または `schemaVersion`（`1`）が `ingest.supportedSchemaVersions` に含まれない場合は、Outbox を破棄せず `held_upgrade` へ保留し更新案内を表示する。
  - `ingest.acceptingUploads === false` の場合は一時停止中として Outbox を `pending` のまま待機する。

### 3.3 Lodestone 簡易認証・再認証・日本DC判定・連携解除

```mermaid
sequenceDiagram
    participant C as "allaganeye-stats"
    participant API as "flstats-api"
    participant L as "Lodestone (固定URL)"

    C->>API: "POST /api/auth/challenge { lodestoneId }"
    API-->>C: "200 { challengeId, oneTimeCode, expiresAt }"
    Note over C: "ユーザーがLodestone自己紹介欄に oneTimeCode を貼付（有効期限60分）"
    C->>API: "POST /api/auth/verify { challengeId }"
    API->>L: "数値検証済み lodestoneId で固定ホストURL取得"
    L-->>API: "プロフィールHTML"
    Note over API: "コード照合 + 日本DC所属判定 (Elemental/Gaia/Mana/Meteor)"
    Note over API: "旧トークン失効・新トークン発行（キャラ名・ワールド名・DC名は不保存）"
    API-->>C: "200 { sessionToken, region: 'JP', reauthenticated }"
    Note over C: "config/auth.json へ保存し、自己紹介欄からのコード削除を案内"
```

#### `POST /api/auth/challenge`
- Request: `{ "lodestoneId": "12345678" }`（先頭 `0` 不可・半角数字 1〜12 桁のみ）
- Response `200 OK`:
```json
{
  "challengeId": "chg_0123456789abcdef0123456789abcdef",
  "oneTimeCode": "AE-STATS-7F3K9M2PQRST",
  "expiresAt": "2026-12-24T01:30:00Z"
}
```
- `lodestoneId` は応答に含まれないため、クライアント側で入力値を保持する。
- 同一 `lodestoneId` あたり 15 分間 5 回まで（超過時 `429 RATE_LIMITED` + `Retry-After: 900`）。認証集中時は `503 AUTH_BUSY`（`Retry-After: 60`）。

#### `POST /api/auth/verify`
- Request: `{ "challengeId": "chg_..." }`
- Response `200 OK`:
```json
{
  "sessionToken": "aes_live_...",
  "region": "JP",
  "reauthenticated": false
}
```
- **再認証仕様**: ツール再インストール等で `oneTimeCode` と `sessionToken` を紛失した場合も、同一 `lodestoneId` で `challenge` → `verify` を再実行すれば新しい `sessionToken` が発行され、旧トークンは失効する。
- **エラー応答**:
  - `400` (`INVALID_LODESTONE_ID` / `CHALLENGE_EXPIRED` / `VALIDATION_ERROR`)
  - `403` (`UNSUPPORTED_DC_REGION`): 日本DC（Elemental / Gaia / Mana / Meteor）以外の場合。個人戦績の記録と全体統計比較は継続利用可能。
  - `403` (`CONTRIBUTOR_SUSPENDED`): 貢献者アカウントが停止されている場合。
  - `404` (`CHARACTER_NOT_FOUND`): 指定 ID のキャラクターが存在しない場合。
  - `409` (`CODE_NOT_FOUND_IN_PROFILE`): 自己紹介欄にコードが見当たらない場合（チャレンジ未消費のため期限内は同じ `challengeId` で再検証可能）。
  - `429` (`RATE_LIMITED`): レート制限超過（`Retry-After` 準拠）。
  - `503` (`AUTH_BUSY` / `LODESTONE_UNAVAILABLE`): 一時混雑または Lodestone メンテナンス時（チャレンジ未消費）。

#### `POST /api/auth/revoke`
- Header: `Authorization: Bearer <sessionToken>`
- Response `200 OK`: `{ "revoked": true }`（`401` の場合でもクライアント側は `config/auth.json` を確実に消去して連携解除を完了する）。

### 3.4 匿名戦績送信（`POST /api/ingest`）

- **送信対象条件（クライアント側不変ガード）**:
  - `collection_mode == "full"` AND `validation_status == "verified"` AND `uploadEnabled == true` AND 有効な `sessionToken` 保持時 AND `patch`（公開APIから取得した登録済みパッチ）が存在 AND 全参加者の `job` が 21 ジョブ英語 3 文字 ID（`JobId::Unknown` なし）のときのみ送信する。
  - Lite 記録・警告付き記録・パッチ未取得・不明ジョブ含む試合は送信しない。
- Headers: `Authorization: Bearer <sessionToken>`, `Content-Type: application/json`, `Content-Encoding: gzip`（`Origin` ヘッダは送らない）。
- 制限: 1 リクエストあたり `matches` は **1〜5 件**、圧縮後・展開後とも **100 KB 以下**。ユーザー単位で 60 分間に新規受理 **10 試合上限**（重複再送は非消費、超過時は `429 RATE_LIMITED` + `Retry-After: 3600`）。
- Request JSON（gzip 圧縮前・許可リスト厳格検証・未知キー拒否）:
```json
{
  "schemaVersion": 1,
  "matches": [
    {
      "matchId": "01JAV3M8Z6Q9X2K4T7R5N1B0CD",
      "mapId": "borderland_ruins",
      "ruleset": "secure",
      "patch": "7.4",
      "playedAt": "2026-12-24T12:34:00Z",
      "startedAt": "2026-12-24T12:20:00Z",
      "endedAt": "2026-12-24T12:34:00Z",
      "durationSec": 868,
      "teamSize": 24,
      "coverage": "full",
      "ownTeamSlot": 1,
      "collectorVersion": "0.1.0",
      "teams": [
        {
          "slot": 1,
          "alliance": "maelstrom",
          "placement": 1,
          "score": 2400,
          "occupationPoints": 2093,
          "enemyKillPoints": 550,
          "dronePoints": 627,
          "icePoints": null,
          "koPointLosses": 870
        }
      ],
      "players": [
        {
          "teamSlot": 1,
          "job": "AST",
          "kills": 4,
          "deaths": 2,
          "assists": 20,
          "damageDealt": 1585319,
          "damageDealtPlayers": null,
          "damageDealtObjects": null,
          "damageTaken": 1095020,
          "healingDone": 1275658,
          "healingTaken": null,
          "occupations": 4,
          "objectives": [
            { "metric": "flag_captures", "value": 4 }
          ]
        }
      ]
    }
  ]
}
```
- **クライアント側フィールド変換ルール**:
  - `matchId`: **26 文字 ULID**（`^[0-9A-HJKMNP-TV-Z]{26}$`）。再送時も同一値を使用。
  - `playedAt`: 必須の ISO 8601 文字列（終了時刻、未取得時は記録時刻）。
  - `durationSec`: `1..=3600` の整数または `null`（`0` は送らない）。
  - `teamSize`: `24`。
  - `teams[]`: `slot` は `1`（黒渦団）/ `2`（双蛇党）/ `3`（不滅隊）、`alliance` は `"maelstrom"` / `"twin_adder"` / `"immortal_flames"`。`dronePoints` は `secure` のみ、`icePoints` は `shatter` のみ設定。`koPointLosses` は画面の負整数から **0 以上の非負整数** へ変換。
  - `players[]` ダメージ・目標マッピング:
    - `shatter`: `damageDealt = damageToPlayers + damageToObjects`、`damageDealtPlayers = damageToPlayers`、`damageDealtObjects = damageToObjects`、`occupations = null`、`objectives = []`。
    - `seize`: `damageDealt = damageToPlayers`、`damageDealtPlayers = damageToPlayers`、`damageDealtObjects = 0`、`occupations = 占拠数`、`objectives = 占拠数 > 0 ? [{ metric: "tomelith_captures", value }] : []`。
    - `triumph`: `damageDealt = damageToPlayers`、`damageDealtPlayers = damageToPlayers`、`damageDealtObjects = 0`、`occupations = null`、`objectives = []`。
    - `naadam`: `damageDealt = damageToPlayers`、`damageDealtPlayers = damageToPlayers`、`damageDealtObjects = 0`、`occupations = holdTimeSec`、`objectives = [{ metric: "ovoo_claim_time", value: holdTimeSec }]`（`0` も実値として含める）。
    - `secure`: `damageDealt = damageToPlayers`、`damageDealtPlayers = null`、`damageDealtObjects = null`、`occupations = 占拠数`、`objectives = 占拠数 > 0 ? [{ metric: "flag_captures", value }] : []`。
    - `healingTaken`: 画面に表示されないため常に `null`。
  - **非含有保証**: `isSelf`・`fingerprint`・`source`・`scoreMax`・`isDraw`・パーティ文字 `A`/`B`/`C`・キャラクター名（自・他問わず）・ホームワールド名・DC名・ローカルタグ・メモは本JSONに一切含めない。
- **Response**:
  - `200 OK`: `{ "ok": true, "accepted": 1, "duplicates": 0, "results": [{ "matchId": "...", "status": "accepted" | "duplicate" }] }` → `results` の `status` に応じて Outbox を `sent` / `deduplicated` へ遷移。
  - `426 Upgrade Required`: `error.compatibility.minCollectorVersion` を取得し、**Outbox データを破棄せず `held_upgrade` へ保留**して更新案内を表示。
  - `401 UNAUTHORIZED`: Outbox を `pending` 保持して送信停止し、再認証を案内。
  - `429 RATE_LIMITED` / `503 UPLOADS_PAUSED` / `5xx` / ネットワーク障害: Outbox を `pending` 保持し、`Retry-After` または指数バックオフ（30s → 2m → 10m → 30m → 1h 上限）で自動再送。
  - `400` / `413` / `415`: スキーマ・サイズ・形式エラーとして `failed_permanent` を記録し無限リトライを防止。
