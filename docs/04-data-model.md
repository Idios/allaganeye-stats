# AllaganEye Stats 基本設計書: データモデル・匿名化・設定管理（Data Model）

> ステータス: 有効（Phase 3 / Issue #4 成果物）
> 最終更新: 2026-12-24
> 対象バージョン: v1（`0.1.0`）
> 上位文書: [`02-requirements.md`](02-requirements.md), [`03-architecture.md`](03-architecture.md)

## 1. プライバシー設計原則（不変条件）

1. **他プレイヤーのキャラクター名・ホームワールド名はローカルSQLiteにも統計サイト送信JSONにも一切保存しない。**
2. 収集中のオンメモリ名寄せキー（`PlayerRowKey { normalized_name, home_world }`）は `MatchCollector` のスコープ内でのみ生存し、試合確定関数 `finalize_match(collector) -> FinalizedMatch` の戻り値型に**他プレイヤー名フィールドが存在しない**（型システムレベルで永続化・送信経路への流出を防止する）。
3. 自キャラクター名・ホームワールド名は、ユーザーがローカル個人戦績を識別・プライバシーマスク制御するための任意メタデータ（`self_character_name`, `self_home_world`）としてローカルにのみ保持可能とし、**統計サイトへの送信ペイロードには一切含めない**。
4. リザルト画面に表示されない項目は `NULL`（JSON上は省略または `null`）とし、推測による `0` 埋めを禁止する。

## 2. オンメモリ名寄せから永続化への破棄フロー

```mermaid
flowchart LR
    A["フレーム抽出行<br/>(キャラ名, ワールド, GC, Alliance, Job, 数値群)"] --> B["オンメモリ MatchCollector<br/>HashMap<(キャラ名, ワールド), RowAccumulator>"]
    B -->|"試合確定 finalize_match()"| C["他プレイヤー名・ワールド名を完全破棄<br/>Drop(MatchCollector)"]
    C --> D["FinalizedMatch<br/>(匿名化 participant_index, is_self, gc, alliance, job, 数値群のみ)"]
    D --> E["ローカル SQLite 保存"]
    D -->|"検算OK & Full & 送信ON"| F["匿名化APIペイロード生成<br/>(自キャラ名・メモ・タグも除外) -> Outbox"]
```

## 3. ローカル SQLite スキーマ設計

保存先: ツール実行ディレクトリ配下 `data/allaganeye_stats.sqlite3`（WAL モード、外部キー制約 ON）。

### 3.1 ER図

```mermaid
erDiagram
    matches ||--o{ match_teams : "has 3"
    matches ||--o{ match_participants : "has 1(Lite) or N(Full)"
    matches ||--o{ match_warnings : "has 0..N"
    matches ||--o{ match_tags : "has 0..N"
    matches ||--o| upload_outbox : "has 0..1"
    public_stats_cache {
        TEXT cache_key PK
        TEXT etag
        TEXT payload_json
        TEXT fetched_at
    }
```

### 3.2 テーブル定義

#### `schema_migrations`
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `version` | `INTEGER` | `PRIMARY KEY` | マイグレーション版番号 |
| `applied_at` | `TEXT` | `NOT NULL` | ISO-8601 UTC 適用日時 |

#### `matches`（試合マスタ）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `match_id` | `TEXT` | `PRIMARY KEY` | UUID v4（Outbox 冪等キー兼ローカル主キー） |
| `recorded_at` | `TEXT` | `NOT NULL` | 記録確定時刻（ISO-8601 UTC） |
| `started_at` | `TEXT` | `NULL` | スコアバー検知開始時刻（途中起動時は `NULL`） |
| `ended_at` | `TEXT` | `NULL` | 試合終了検知時刻 |
| `duration_sec` | `INTEGER` | `NULL` | 試合時間（秒）。リザルト `経過時間` 優先、未取得時 `NULL` |
| `patch_version` | `TEXT` | `NULL` | 公開APIから自動取得した現行パッチ（例: `7.4`）、未取得時 `NULL` |
| `rule_id` | `TEXT` | `NOT NULL` | `secure` / `seize` / `shatter` / `triumph` / `naadam` |
| `map_id` | `TEXT` | `NOT NULL` | `borderland_ruins` / `seal_rock` / `fields_of_glory` / `onsal_hakair` / `worqor_chate` |
| `collection_mode` | `TEXT` | `NOT NULL` | `lite` / `full` |
| `validation_status` | `TEXT` | `NOT NULL` | `lite_only` / `verified` / `warning` |
| `own_gc` | `TEXT` | `NOT NULL` | `maelstrom` / `adder` / `flames` |
| `own_rank` | `INTEGER` | `NOT NULL` | 自チーム順位（`1` / `2` / `3`、同順位許容） |
| `is_draw` | `INTEGER` | `NOT NULL` | `0` または `1` |
| `participant_count` | `INTEGER` | `NOT NULL` | 保存された参加者数（Lite=`1`、Full=`<=72`） |
| `self_character_name` | `TEXT` | `NULL` | 任意ローカル表示用（プライバシーマスク対象・**送信禁止**） |
| `self_home_world` | `TEXT` | `NULL` | 任意ローカル表示用（プライバシーマスク対象・**送信禁止**） |
| `memo` | `TEXT` | `NOT NULL DEFAULT ''` | ユーザー任意メモ（**送信禁止**） |
| `fingerprint` | `TEXT` | `NULL` | 検算通過Full試合の重複排除フィンガープリント（SHA-256 hex） |

#### `match_teams`（3チーム戦績・内訳）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `match_id` | `TEXT` | `NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE` | 試合ID |
| `gc` | `TEXT` | `NOT NULL` | `maelstrom` / `adder` / `flames` |
| `rank` | `INTEGER` | `NOT NULL` | 順位（`1`〜`3`） |
| `score` | `INTEGER` | `NOT NULL` | 最終スコア（戦術値 / 情報値 / 戦略値） |
| `score_max` | `INTEGER` | `NOT NULL` | 上限値（`2400` / `700` / `1600` / `1400`） |
| `pts_occupation` | `INTEGER` | `NULL` | 拠点/リス占拠ポイント（内訳未取得時 `NULL`） |
| `pts_kills` | `INTEGER` | `NULL` | 敵兵撃破ポイント（未取得時 `NULL`） |
| `pts_objectives` | `INTEGER` | `NULL` | 制圧戦モンスター討伐 / 砕氷戦氷破壊ポイント（他ルールは `NULL`） |
| `pts_ko_loss` | `INTEGER` | `NULL` | 戦闘不能損失ポイント（負値または絶対値規約を統一: **符号付き負整数**、未取得時 `NULL`） |
| `PRIMARY KEY` | | `(match_id, gc)` | 1試合につき3レコード |

#### `match_participants`（匿名化プレイヤー戦績 — **他プレイヤー名カラムなし**）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `match_id` | `TEXT` | `NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE` | 試合ID |
| `participant_idx` | `INTEGER` | `NOT NULL` | 試合内匿名連番（`0`..`N-1`、確定時にソート順非依存の正規化順で採番） |
| `is_self` | `INTEGER` | `NOT NULL` | 自キャラ行=`1`、他プレイヤー=`0` |
| `gc` | `TEXT` | `NOT NULL` | `maelstrom` / `adder` / `flames` |
| `alliance` | `TEXT` | `NULL` | `A` / `B` / `C`（取得不可時 `NULL`） |
| `job_id` | `TEXT` | `NOT NULL` | 21ジョブ英語3文字ID（`PLD`, `WAR`, `DRK`, `GNB`, `WHM`, `SCH`, `AST`, `SGE`, `MNK`, `DRG`, `NIN`, `SAM`, `RPR`, `VPR`, `BRD`, `MCH`, `DNC`, `BLM`, `SMN`, `RDM`, `PCT`）または `UNKNOWN` |
| `kills` | `INTEGER` | `NOT NULL` | K |
| `deaths` | `INTEGER` | `NOT NULL` | D |
| `assists` | `INTEGER` | `NOT NULL` | A |
| `damage_to_players` | `INTEGER` | `NOT NULL` | 与ダメージ（砕氷戦は `対人与ダメージ量`、他4ルールは `総与ダメージ量`） |
| `damage_to_objects` | `INTEGER` | `NULL` | オブジェクト与ダメージ（砕氷戦の `対物与ダメージ量` のみ値あり、他4ルールは `NULL`） |
| `damage_taken` | `INTEGER` | `NOT NULL` | 総被ダメージ量 |
| `healing` | `INTEGER` | `NOT NULL` | 総与ヒール量 |
| `occupations` | `INTEGER` | `NULL` | 拠点占拠回数（`secure` / `seize` のみ、他は `NULL`） |
| `hold_time_sec` | `INTEGER` | `NULL` | 総確保時間秒（`naadam` のみ、他は `NULL`） |
| `PRIMARY KEY` | | `(match_id, participant_idx)` | |

#### `match_warnings`（警告詳細）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `id` | `INTEGER` | `PRIMARY KEY AUTOINCREMENT` | 連番 |
| `match_id` | `TEXT` | `NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE` | 試合ID |
| `code` | `TEXT` | `NOT NULL` | `SCROLL_TOP_MISSING`, `SCROLL_BOTTOM_MISSING`, `SCROLL_GAP_DETECTED`, `BREAKDOWN_MISSING`, `BREAKDOWN_SUM_MISMATCH`, `CARD_TOTAL_MISMATCH`, `RANK_ORDER_INVALID`, `CONSERVATION_OUTLIER`, `LOW_OCR_CONFIDENCE`, `NAME_COLLISION_RISK` 等 |
| `detail` | `TEXT` | `NOT NULL` | ユーザー表示用の具体的理由（個人名を含めない） |

#### `match_tags`（ユーザー任意タグ）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `match_id` | `TEXT` | `NOT NULL REFERENCES matches(match_id) ON DELETE CASCADE` | 試合ID |
| `tag` | `TEXT` | `NOT NULL` | 任意タグ文字列（**送信禁止**） |
| `PRIMARY KEY` | | `(match_id, tag)` | |

#### `upload_outbox`（送信キュー）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `match_id` | `TEXT` | `PRIMARY KEY REFERENCES matches(match_id) ON DELETE CASCADE` | 冪等ID（検算合格 Full 試合のみ投入） |
| `status` | `TEXT` | `NOT NULL` | `pending` / `sending` / `sent` / `deduplicated` / `held_upgrade` / `failed_permanent` |
| `payload_json` | `TEXT` | `NOT NULL` | 匿名化済み送信用JSON（個人名・タグ・メモ非含有） |
| `attempt_count` | `INTEGER` | `NOT NULL DEFAULT 0` | 試行回数 |
| `next_retry_at` | `TEXT` | `NULL` | 次回再送予定時刻（UTC） |
| `last_error` | `TEXT` | `NULL` | 直近エラー要約（トークン非含有） |
| `created_at` | `TEXT` | `NOT NULL` | キュー投入時刻 |
| `updated_at` | `TEXT` | `NOT NULL` | 最終更新時刻 |

#### `public_stats_cache`（送信不要の全体統計比較用キャッシュ）
| カラム | 型 | 制約 | 説明 |
| --- | --- | --- | --- |
| `cache_key` | `TEXT` | `PRIMARY KEY` | 例: `patches`, `summary:7.4:all`, `summary:7.4:secure` |
| `etag` | `TEXT` | `NULL` | HTTP `ETag` ヘッダ値 |
| `payload_json` | `TEXT` | `NOT NULL` | 公開集計JSON |
| `fetched_at` | `TEXT` | `NOT NULL` | 最終取得時刻（UTC） |

## 4. 匿名化変換と試合フィンガープリント仕様

### 4.1 統計サイト送信ペイロードからの除外項目（厳格規定）
- `self_character_name`, `self_home_world`, ワールド名・DC名、`memo`, `tags` は**送信JSONへ一切含めない**。
- 他プレイヤーのキャラ名・ワールド名は `FinalizedMatch` 時点で既に破棄済み。
- `participants` 配列は送信前に `(gc, job_id, kills, deaths, assists, damage_to_players, damage_to_objects, damage_taken, healing)` の決定論的順序でソートし、元の名前順（アルファベット順）の推測すら困難にする。

### 4.2 複数ユーザー同一試合の重複排除フィンガープリント

PC時計ズレや自チームの違いに依存しないよう、試合そのものの不変統計値のみから正規化文字列を生成して SHA-256 を計算する。

- 構成要素:
  1. `rule_id`
  2. `duration_sec`（未取得時は `"null"`）
  3. 3GC固定順（`maelstrom`, `adder`, `flames`）の `(score, pts_occupation, pts_kills, pts_objectives, pts_ko_loss)`
  4. 決定論的ソート済み全参加者のタプル列 `(gc, job_id, kills, deaths, assists, damage_to_players, damage_to_objects, damage_taken, healing)`（`is_self` を除外！）
- これにより、**同じ試合に参加していた別のプレイヤー（別GC・別PC時計）が両方送信しても、完全に同一の `fingerprint` となる**。

## 5. ツール同階層の設定ファイル構成（Portable ZIP準拠）

OS レジストリや `%APPDATA%`、Windows 資格情報マネージャーには書き込まず、実行ファイル同階層の `config/` 配下に集約する。フォルダ削除のみで完全アンインストールが完了する。

| ファイルパス | 内容 | セキュリティ・Git管理規定 |
| --- | --- | --- |
| `config/settings.json` | `captureMode` (`"dxgi_dda"` / `"wgc"`), `uploadEnabled` (`false` 既定), `saveResultScreenshots` (`false` 既定), `privacyMaskEnabled`, `apiBaseUrl`（通常既定固定）, `pollingPreset` | `.gitignore` 除外、デバッグ採取ZIPから厳格除外 |
| `config/auth.json` | `lodestoneId`, `sessionToken`, `verifiedAt`, `regionVerified` (`"JP"`) | `.gitignore` 除外、**ログ出力・デバッグ採取ZIP・クラッシュダンプから厳格除外**。連携解除時にファイル削除またはトークン消去 |
| `data/allaganeye_stats.sqlite3` | ローカル個人戦績・Outbox・公開統計キャッシュ | `.gitignore` 除外、デバッグ採取ZIPから除外 |
| `screenshots/`（任意・既定 OFF） | ユーザー設定 ON 時のみリザルトウィンドウ PNG（メイン 1＋内訳 1）をローカル保存 | `.gitignore` 除外、統計サイト非送信、デバッグ採取ZIP・Portable ZIP から除外 |
| `debug_captures/`（デバッグ版のみ） | 1試合1フォルダの評価データ（`meta.json`, `frames/`, `ocr_trace.jsonl`, `validation.json`, `perf.jsonl`） | `.gitignore` 除外、リリースビルドでは生成ロジック自体をコンパイル除外 |
