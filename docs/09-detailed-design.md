# AllaganEye Stats 詳細設計書（Detailed Design）

> ステータス: 有効（Phase 4 / Issue #8 成果物・Gate 4 基準）
> 最終更新: 2026-12-27
> 対象バージョン: v1（`0.1.0`）
> 上位文書: [`03-architecture.md`](03-architecture.md)〜[`08-system-test-spec.md`](08-system-test-spec.md)

## 1. 画像認識パイプライン詳細（`crates/core`）

### 1.1 前処理・ウィンドウアンカー・UIスケール推定
1. **リザルト本体検出 (`detect_result_window`)**:
   - 入力 RGB 画像を 1/4 ダウンサンプリングし、羊皮紙調背景色域（`R > 200`, `G > 190`, `B > 170`, `R >= B`, `R - B < 45`, `R < 250`）をマスク化。
   - 水平連続ラン長 `>= 80`（実寸 320px 相当）またはモーダル分割行（総数 `>= 45` かつ連続ラン `>= 18`）を持つ行クラスタと列ヒストグラムからテーブル本体矩形 `(tx, ty, tw, th)` を特定する。Pass 1 は従来通り `strong_col = y_span / 3` で外縁の明背景地形混入を防止し、大型モーダルで水平分割された場合（`x_span < 100` または `x_span / y_span < 1.05`）のみ Pass 2 で `bridge_col = y_span / 12` による内部橋渡し＋外縁 `strong_col` トリムでウィンドウ幅を復元する。そのうえで 10行スクロール領域を挟む全幅の水平区切り線ペア（間隔 `0.335〜0.375 × ww`、被覆率 `>= 0.70`）で縦座標を厳密キャリブレーション（`h = table_h / 0.4810`, `y = y_b - 0.4050 * h`）する。平滑羊皮紙テクスチャ検査はヘッダ・左右余白を含めた `(0.03..0.97, 0.08..0.88)` で評価する。これにより大型モーダル表示中およびウィンドウ直下の明背景・別 UI による検出欠落や `win.y` ズレを防止する。
   - **UIスケール係数 `s`**: 基準幅 `760.0 px`（100% 相当）に対する `s = ww / 760.0` で推定し、行ピッチ・セル座標・アイコンサイズをすべて `s` に比例スケーリングする。
2. **4UIテーマ自動判定・極性正規化 (`normalize_panel_theme`)**:
   - `内訳項目` モーダルおよび任意パネル領域について、四隅・余白の低エッジ画素の中央値輝度 `L_bg` および色相 `(R, G, B)` を計測する。
   - 判定基準:
     - `L_bg < 110` かつ `B > R + 18` → **`ClearBlue`（クリアブルー・暗背景明文字）** → 輝度反転＋局所コントラスト伸張
     - `L_bg < 110` かつ `B > R + 6`（濃紺グラデ） → **`Classic`（クラシック・暗背景明文字）** → 輝度反転＋局所コントラスト伸張
     - `L_bg < 110`（無彩色〜暗灰） → **`Dark`（ダーク・暗背景明文字）** → 輝度反転（`255 - L`）＋ガンマ補正
     - `L_bg >= 110` → **`Light`（ライト・明背景暗文字）** → そのまま局所適応コントラスト正規化
   - 透過背景ノイズ対策: セル単位の 85 パーセンタイル輝度を局所背景 `bg_local` とし、適応閾値 `thresh = max(20, bg_local - 42)` で文字インクを分離する。

### 1.2 行・列・スクロールバー検出
1. **行バンド分割 (`detect_table_rows`)**:
   - テーブル右半分（数値列領域）の水平インク密度投影から、ヘッダ1行＋先頭固定自キャラ行（Row 0）＋スクロール領域最大10行（Row 1..10）の縦バンド `(y, h)` を抽出する。
   - `LIGHT PARTY` や `MIP推薦` 等の重畳により、特定行の平均輝度または高彩度金画素比率が異常値（金/橙色画素率 `> 18%` 等）を示した場合、その行の該当セルに `occluded = true` フラグを付与し多数決の票から除外する。
2. **スクロールバー位置推定 (`detect_scrollbar_position`)**:
   - **モーダル検出 (`detect_breakdown_modal` / `detect_breakdown_modal_on_screen_fallback`)**: 探索領域を `win` 内の `(0.04..0.96, 0.16..0.96)` に拡張し、暗部判定輝度 `l < 110`、横幅 `0.42 × win.w` 以上（最終 `mw ∈ [0.40, 0.96] × win.w`）、高さ `mh ∈ [0.24, 0.80] × win.h`、かつ縦横比 `mw / mh <= 3.55` を必須とする。これにより4行構成の `内訳項目` モーダル（`naadam` 等）や軽度透過を許容しつつ、高さの低い横長の確認ダイアログ（退出確認モーダル等: `~0.195 × win.h`, `mw / mh ~= 3.88`）や `REWARD` バー（`~0.08 × win.h`）を除外する。またリザルトウィンドウを画面左右へ寄せた環境（4K / ウルトラワイド）でウィンドウ内にモーダルが収まらない場合は、画面中央帯（`x ∈ [0.20, 0.80]`, `y ∈ [0.15, 0.85]`）のフォールバック探索を行い、検算一致2陣営以上（かつスコアカード2枚以上取得時は2陣営以上一致）を満たす場合のみ採用する。
   - テーブル右端のスクロールバー溝（相対 `x ∈ [0.987, 0.994]`、上下矢印を動的検出して矢印間区間を採用し、MIP ポップアップ等の誤検出防止のため矢印高さを `<= 0.040 × wh` に制限。未検出時のみ既定 `y ∈ [0.454, 0.836]` へフォールバック）の垂直輝度プロファイルから、暗部基準 **2パーセンタイル**（72人試合の約 `7.5%` つまみを捉えるため）を用いてつまみ（サム）区間 `[thumb_top, thumb_bot]` を検出する。
   - 正規化位置 `pos = (thumb_top - track_top) / max(1, (track_bot - track_top) - thumb_h) ∈ [0.0, 1.0]` を算出。
   - **端点判定閾値**: `pos <= 0.03` で先頭到達（`top_reached = true`）、`pos >= 0.97` で末尾到達（`bottom_reached = true`）。トラックコントラストが `< 12.0` のとき（フェードイン・重畳・トラック未検出）は `1.0/1.0` を捏造せず `None` を返す。総行数が10行以下の場合（つまみ占有率 `>= 0.95`）は先頭・末尾とも到達扱い（ただし `saw_full_activity` は立てない）。

### 1.3 アイコン・数値・テキスト認識
1. **GC / アライアンス判定**:
   - 各行のジョブアイコン右隣（アライアンスバッジ領域）の代表色相から GC を分類（赤優位 `R - B > 45 && R > 130` → `Maelstrom`、黄/金優位 `R > 140 && G > 120 && B < 100` → `Adder`、青優位 `B - R > 35 && B > 120` → `Flames`）。
   - バッジ内グリフの 3 クラス NCC（`A` / `B` / `C`）でアライアンス文字を判定。
2. **21ジョブアイコン重み付き NCC**:
   - `win.w * 0.0295` を想定正方形サイズとし、行ピッチ内に収まる縦探索窓（`±0.62 * expected`）で輝度 `< 165` の暗枠を検出。下端の明るい金枠が欠ける場合に対応するため、検出ボックスと上端基準の正方形（`cw × cw`）の両方を評価して高スコア側を採用する。
   - 16×16 に双線形リサイズしたアイコンパッチに対し、外周枠の重みを落とした中心重視ガウス重み付き NCC を計算。`best >= 0.58 && margin >= 0.04` または `best >= 0.44 && margin >= 0.10` で確定（未満は `UNKNOWN` フォールバック）。
3. **純Rust 数字テンプレート NCC (`DigitRecognizer`)**:
   - セル内インクを列投影で文字単位に分割し、幅広結合文字（`gw > gh * 1.15`）は等幅ピッチ推定で分割。
   - 各文字パッチを `12×16` に双線形正規化（ゼロ平均・単位ノルム）し、0〜9・`:`・`/`・`+`・`-` のマルチサンプル基準テンプレートと `±1px` シフト探索付き NCC を計算。
   - 信頼度 = 全桁 NCC の最小値。`min_ncc < 0.72` のセルは低信頼度票として重み減衰（`< 0.55` は棄却）。
4. **テキストOCR抽象化 (`TextOcrProvider`)**:
   - `キャラクター名`＋`ホームワールド` 2列ストリップおよび極性正規化済み `内訳項目` モーダルに対して `TextOcrProvider`（実機では `Windows.Media.Ocr (ja)`、単体テストではモック実装）を呼び出す。
   - `内訳項目` モーダル OCR はアンチエイリアスを保持する単純極性反転（`Triangle` で幅約 `1600px` 相当、`1.0〜3.0` 倍にクランプ）を Pass 1 として実行し、検算合計一致を満たさない／欠落した GC がある場合のみコントラスト伸張版へ自動フォールバックする（高透過テーマ対応）。縦方向データ帯（`0.12〜0.83`）外のアイコン/`閉じる` ボタンおよび日本語ラベルを除外したうえで、全角数字・類似文字の正規化と高さ比例の行クラスタリング（`max(16.0, 0.035 * crop_h)`）を適用する。
   - キャラ名・ワールド名は空白正規化（連続空白を単一スペース化、前後トリム）のうえ、ホームワールド名は FF14 現行ワールド辞書（日本DC 32ワールド＋海外DC）との最長/編集距離1補正で誤読を防ぐ。
5. **スコアカード厳格化・高速化と誤検知ハードゲート (`parse_score_cards` / `parse_result_frame`)**:
   - `parse_result_frame` は `rgb.clone()` を排した直接グレースケール変換（`imageops::colorops::grayscale`）を使用し、スコアカード各枠のトップハット変換は分離型 1D 最大値フィルタ（`PrecomputedTopHat`: 水平・垂直2パス事前計算）をカード毎に1回のみ実行して NCC 探索を高速化する。
   - スコアカードの `/` は NCC `>= 0.45`、分母数字は `>= 0.42`、分子数字は `>= 0.40` を必須とし、分母は公式上限 `{700, 1400, 1600, 2400}` かつコンセンサス一致のみ採用する。未読カードに偽の `0` スコアを生成しない。
   - `parse_result_frame` は「有効行 `>= 1` かつ（有効カード `>= 2` または有効行 `>= 3`）」または「内訳 `>= 2` 陣営かつ（有効カード `>= 1` または有効行 `>= 1`）」を満たさないフレームを破棄し、`CollectionStateMachine` でも `participants.is_empty()` や単発 `0/0/0` を保存しない。

### 1.4 オンメモリ名寄せ・信頼度加重多数決・破棄
- **主キー**: `PlayerRowKey { name: String, world: String }`（`MatchCollector` 内部のプライベート構造体）。
- **単一 `is_self` 保証・OCR名揺れ重複排除**: 先頭固定自キャラ行は常に既存の `self_key` へ統合し、`is_self == true` が複数化しないことを保証する。スクロール行の未登録キーは、主要数値（与ダメ・被ダメ・ヒールのうち2項目以上非ゼロ）を含む数値シグネチャが既存行と完全一致し同一フレーム内で未使用であれば、一時的な見切れ行のジョブ誤読を問わず既存キーへ統合する（同名キー衝突 `NAME_COLLISION_RISK` 検知は維持）。さらに `finalize()` では多数決確定後に、同一フレームで共起していないキー同士について確定数値シグネチャおよびルール固有指標（`occupations` / `hold_time_sec`）の一致を確認して統合（投票合算）し、初回フレームの1桁誤読＋名前揺れによる重複を排除する。
- **ルール・自GC・チームスコアの多数決**: 退出直前フェードフレーム（全カード `score == 0`）による有効スコアの上書きを禁止し、加重多数決で確定する。
- **実スクロール判定・モーダル中保護・未判別ジョブ非投票**: `thumb_ratio < 0.90` かつ初期位置から `>= 0.08` 移動が 2 フレーム継続（または `>= 0.25` ジャンプ）した場合のみ `Full` 活動と判定し、行飛び判定は同一ソート順で `>= 0.08` 移動かつ重複行 0 の場合（モーダル表示中かつ表示行 `< 7`、または表示行 `< 4` の重畳フレームを除外）に限定する。`JobId::Unknown` は多数決の票へ投入せず、全フレーム未判別の場合のみ `UNKNOWN` として警告・送信ブロックする。検算一致済みの `team_breakdowns` は不整合なフェードフレームで上書きしない。
- **短縮名衝突検知**: キャラ名がイニシャル形式（`.` を含む短縮形）かつ同一 `(name, world)` に異なる `(gc, job_id)` が同一試合内で観測された場合、`NAME_COLLISION_RISK` 警告を付与する。
- **信頼度加重多数決**: 各数値フィールドは観測値ごとの信頼度スコア総和が最大となる値を採用。
- **試合確定時の破棄**: `MatchCollector::finalize()` は `MatchCollector` を**所有権ムーブで消費（Drop）**し、他プレイヤーの `PlayerRowKey` を含まない `FinalizedMatch` のみを返す。

## 2. スクロール連続性検証・数学的自動検算ルール

### 2.1 スクロール連続性検証（`ContinuityVerifier`）
1. **モード A（`すべて` タブ）**:
   - `top_reached == true`（`pos <= 0.03`） AND `bottom_reached == true`（`pos >= 0.97`）
   - 観測フレーム列（スクロールバー位置変化あり、ソート順が同一の連続区間）において、隣接フレーム `F[i]` と `F[i+1]` のスクロール領域（Row 1..10）のキー集合に **1行以上の重複**（`|keys(F[i]) ∩ keys(F[i+1])| >= 1`）が存在すること。
   - ソート順が途中で切り替わった場合は、同一ソート区間ごとに連続区間カバレッジを統合評価し、0%〜100% 全体の連続被覆が未達なら `SCROLL_GAP_DETECTED` を付与する。
2. **モード B（3GC個別タブ併用）**:
   - `maelstrom` / `adder` / `flames` の3タブすべてで端点到達＋重複行チェーンが成立していること。1タブでも不足すれば `SCROLL_GAP_DETECTED` / `SCROLL_BOTTOM_MISSING` を付与。
3. **途中退出（72人未満）の許容**:
   - 参加者総数 `N` が `24 <= N <= 72` の範囲にあり、上記連続性 AND 条件を満たしていれば 72人未満でも正常合格とする。

### 2.2 数学的整合性検証（`MathVerifier`）
Full 送信許可（`validation_status = Verified`）には以下**すべて**の合格を必須とする。

1. **チーム内訳完全検算（必須）**:
   - 3チームすべてで `内訳項目` が取得済みであること（未取得 → `BREAKDOWN_MISSING`）。
   - 各チームについて:
     - `pts_occupation + pts_kills + pts_objectives.unwrap_or(0) + pts_ko_loss == breakdown_total`（厳密一致、不一致 → `BREAKDOWN_SUM_MISMATCH`）
     - `breakdown_total == card_score`（メイン画面3GCカード値と厳密一致、不一致 → `CARD_TOTAL_MISMATCH`）
     - `0 <= card_score <= rule.score_max`
2. **順位・DRAW 整合（必須）**:
   - 3チームの `(rank, score)` が降順整合すること（`score_a > score_b => rank_a < rank_b`、`score_a == score_b => rank_a == rank_b`）。違反時 → `RANK_ORDER_INVALID`。
   - `is_draw`: 1位が2チーム以上、または同スコアチームが存在する場合 `true`。
3. **全体保存則・外れ値チェック**:
   - 全参加者の総KO数 `sum_k` と総デス数 `sum_d` の関係: 環境死・途中退出を考慮し、`sum_k <= sum_d + 15` かつ `sum_d <= sum_k + 40`（極端な乖離 → `CONSERVATION_OUTLIER`）。
   - 対物ダメージのないルール（`seize` / `triumph` / `naadam`）では、総与ダメージ `sum_dmg` と総被ダメージ `sum_taken` の比が妥当範囲（`0.55 <= sum_dmg / max(1, sum_taken) <= 1.65`、バリア・軽減・途中退出を考慮）に収まること。
   - 単一プレイヤー値域上限（桁増え誤読防止）: `kills <= 60`, `deaths <= 40`, `assists <= 150`, `damage_to_players <= 15_000_000`, `damage_to_objects <= 15_000_000`, `damage_taken <= 15_000_000`, `healing <= 15_000_000`, `occupations <= 50`, `hold_time_sec <= 1200`。超過時 → `VALUE_OUT_OF_RANGE`。

## 3. Outbox 状態遷移・再送制御・現行パッチ自動取得（`crates/api`）

- **状態遷移**: `pending` → `sending` → (`sent` | `deduplicated` | `held_upgrade` | `pending` [backoff] | `failed_permanent`)
- **バックオフ**: `attempt = 1..5` で `30s`, `120s`, `600s`, `1800s`, `3600s`（上限1時間）。`Retry-After` ヘッダがある場合はその秒数を優先。
- **HTTP 426**: `status = held_upgrade` とし自動再送を停止（レコードは削除しない）。アプリ更新後に `minClientVersion` を満たしたタイミングで `pending` へ自動復帰する。
- **HTTPS 強制ガード**: `ApiClient::new(base_url, allow_local_mock)` は `https://` 以外を拒否する（`allow_local_mock == true` かつホストが `127.0.0.1` / `localhost` の場合のみ HTTP 許可）。

## 4. デバッグビルド専用採取仕様（`crates/debug_capture`）

- **コンパイル時分離**: `src-tauri/Cargo.toml` の optional feature `debug-capture`（既定 OFF）でのみ有効化。リリースビルドでは生フレーム保存・採取ディレクトリ生成・ZIP出力の全コードがコンパイル対象外となる。
- **保存構造（1試合1フォルダ: `debug_captures/<YYYYMMDD_HHMMSS>_<match_id_short>/`）**:
  - `meta.json`: ビルド版、ルール、UIテーマ判定、解像度、キャプチャ方式、終了ステータス、警告コード一覧
  - `frames/f_<seq>_<tag>.png`: トリガー・スクロール遷移（`result`）・モーダル（`modal`）・ジョブ未判別（`unkjob`）・スコアカード欠落（`cardmiss`）・棄却候補（`rejected`）時のリザルト領域クロップPNG
  - `ocr_trace.jsonl`: 毎フレームの検出矩形（`window_rect`, `modal_rect`）、ルール/スコア/内訳、スクロール位置、未判別ジョブ数・ジョブ列（`unknown_jobs`, `row_jobs`）、およびアクティブ収集中のウィンドウロスト（`result_window_lost: true`、1試合最大8件）。他プレイヤーのキャラ名・ワールド名は一切記録しない
  - `validation.json`: 連続性検証・チーム検算・全体保存則の判定詳細
  - `perf.jsonl`: 状態別処理時間（ms）・メモリ使用量
- **ZIPエクスポート除外規定（テスト必須）**:
  - ZIP化対象は指定試合フォルダ内の許可ファイル（`meta.json`, `validation.json`, `ocr_trace.jsonl`, `perf.jsonl`, `frames/*.png`）のホワイトリストのみ。
  - `config/`, `settings.json`, `auth.json`, `sessionToken`, `oneTimeCode`, `Bearer ` トークン文字列を一切含まないことを出力前バリデーションおよび単体テストで検証する。

### 4.2 ユーザー向け任意スクリーンショット保存仕様（`src-tauri/src/screenshots.rs`）
- **設定キー**: `config/settings.json` の `saveResultScreenshots`（`#[serde(default)]`、既定 `false`）。
- **保持・品質スコア選定（`ResultScreenshotBuffer`）**:
  - 既定 OFF のときは画像をクロップ・保持・保存しない。
  - メインリザルト候補（`meta.modal_rect.is_none()`）は、`1 + (スクロール先頭 0.05 以下 ? 200 : 0) + (3GCカード揃い ? 100 : 0) + (経過時間あり ? 50 : 0) + 非オクルージョン行数` が最大のフレームを 1 枚保持する。
  - 内訳モーダル候補（`meta.modal_rect.is_some()`）は、`obs.team_breakdowns` の読取に成功したフレーム（`Some(bds)`）のみ保持し、陣営数が多いフレームを優先する（未解析の確認ダイアログ等は保存しない）。
- **保存先・ファイル命名・パス検証**:
  - 保存先: 実行ファイル同階層の `screenshots/`。
  - ファイル名: `{YYYYMMDD_HHMMSS}_{rule_id}_{match_id}_result.png` / `{YYYYMMDD_HHMMSS}_{rule_id}_{match_id}_breakdown.png`。
  - `match_id` は英数字・`-`・`_` のみ（1〜64文字）を許可し、パストラバーサルを防止する。
- **送信・配布境界**: SQLite DB・Outbox 送信 JSON・デバッグ採取 ZIP・Portable ZIP には一切含めない。

## 5. Tauri IPC コマンド契約・エラーコード体系

### 5.1 IPC コマンド一覧（数値手動修正・オフライン取込コマンドは存在しない）
- 監視制御: `get_monitor_status`, `start_monitoring`, `stop_monitoring`
- 戦績参照・タグ/メモ: `list_matches`, `get_match_detail`, `get_personal_summary`, `update_match_tags_memo`, `get_match_screenshots`, `list_screenshot_map`, `open_match_screenshot`, `open_screenshots_folder`
- 公開統計比較（未認証OK）: `fetch_public_patches`, `fetch_public_summary`
- 設定・認証: `get_settings`, `update_settings`, `get_auth_status`, `auth_request_challenge`, `auth_verify_challenge`, `auth_revoke`, `flush_outbox`
- ビルド情報・デバッグ限定: `get_build_info`,（`#[cfg(feature = "debug-capture")]` 限定）`export_debug_bundle`

### 5.2 エラーコード体系
| コードプレフィックス | 領域 | 例 |
| --- | --- | --- |
| `CAP_*` | 画面キャプチャ | `CAP_WINDOW_NOT_FOUND`, `CAP_ACCESS_LOST`, `CAP_TRANSIENT`, `CAP_INIT_FAILED` |
| `REC_*` | 認識・検算 | `REC_LOW_CONFIDENCE`, `REC_VALIDATION_FAILED` |
| `DB_*` | SQLite・設定 | `DB_MIGRATION_FAILED`, `DB_IO_ERROR`, `CFG_PARSE_ERROR` |
| `API_*` | 統計サイト通信・認証 | `API_HTTPS_REQUIRED`, `API_UPGRADE_REQUIRED`, `API_UNSUPPORTED_DC`, `API_UNAUTHORIZED`, `API_RATE_LIMITED`, `API_LODESTONE_UNAVAILABLE`, `API_NETWORK_ERROR` |

- **キャプチャエラー分類・復帰ポリシー**:
  - **Tier 0（正常待機）**: `CAP_WINDOW_NOT_FOUND`、`WAIT_TIMEOUT`（`Ok(None)`）。エラー・警告なし。
  - **Tier 1（一時異常）**: `CAP_ACCESS_LOST`、`CAP_TRANSIENT`（`E_ACCESSDENIED 0x80070005`, `DXGI_ERROR_SESSION_DISCONNECTED`, `NOT_CURRENTLY_AVAILABLE`, `MODE_CHANGE_IN_PROGRESS`, `DEVICE_REMOVED`, `DEVICE_RESET`）。`last_error`・`advisory` を出さず `1s → 2s → 5s` 指数バックオフで静かに再初期化・復帰（詳細はデバッグログのみ）。
  - **Tier 2（持続異常）**: 非一時エラーが 10 秒以上継続、または黒フレーム 5 連続以上のみ、`advisory` バナーで対処案内（生 HRESULT は一般 UI に非露出）。正常フレーム／タイムアウト復帰で `DXGI_INIT_FAILED` / `DXGI_CAPTURE_ERROR` バナーを自動クリア。
  - **Tier 3（直接失敗）**: DB 保存失敗（`last_error` に独立保持し、キャプチャ正常復帰ではクリアしない）・認証入力失敗・フォルダ開放失敗等は即時に日本語表示し、次回成功時にクリア。

### 5.3 ログ出力規約
- 構造化ログ（`tracing`）を使用。**`sessionToken`、`oneTimeCode`、`Authorization` ヘッダ値、他プレイヤー名・ワールド名をログ出力に含めることを禁止**する（認証DTOの `Debug` 実装でトークンを `[REDACTED]` マスク）。

## 6. 開発環境・品質ツール基盤・再現コマンド

どの PC でも `git clone` 後に同一品質基準でビルド・検証できるよう、以下をリポジトリルートに固定する。

- `rust-toolchain.toml`: Rust `1.95.0`（`rustfmt`, `clippy` 同梱）
- `rustfmt.toml`, `.gitattributes`（LF統一・UTF-8）, `.gitignore`
- `.nvmrc`, `package.json`（Prettier / ESLint / TypeScript / Vitest）

### 標準検証コマンド
```powershell
# Rust 側（フォーマット・Clippy・全クレート単体/結合テスト）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# フロントエンド側（フォーマット・Lint・型チェック・単体テスト・ビルド）
npm run format:check
npm run lint
npm run typecheck
npm test
npm run build
```
