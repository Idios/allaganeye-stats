use crate::model::{FinalizedMatch, GrandCompany, JobId, MatchWarning, WarningCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerificationReport {
    pub passed: bool,
    pub warnings: Vec<MatchWarning>,
}

/// Run full mathematical integrity verification on a Full match.
/// Any failure blocks upload (`ValidationStatus::Warning`) with 0% tolerance for arithmetic mismatch.
pub fn verify_match(m: &FinalizedMatch) -> VerificationReport {
    let mut warnings = Vec::new();

    // 1. Participant count sanity (24..=72 allows mid-match leavers while rejecting partial captures)
    if m.participants.len() < 24 || m.participants.len() > 72 {
        warnings.push(MatchWarning {
            code: WarningCode::ParticipantCountOutOfRange,
            detail: format!(
                "取得参加者数（{}人）が妥当範囲（24〜72人）外です",
                m.participants.len()
            ),
        });
    }

    // 2. Exact 3-team breakdown arithmetic + card score equality
    for gc in GrandCompany::ALL {
        let Some(team) = m.teams.iter().find(|t| t.gc == gc) else {
            warnings.push(MatchWarning {
                code: WarningCode::BreakdownMissing,
                detail: format!("{} のチームスコアが欠落しています", gc.as_str()),
            });
            continue;
        };
        if team.score > m.rule_id.score_max() {
            warnings.push(MatchWarning {
                code: WarningCode::ValueOutOfRange,
                detail: format!(
                    "{} のスコア({})が上限({})を超えています",
                    gc.as_str(),
                    team.score,
                    m.rule_id.score_max()
                ),
            });
        }
        match &team.breakdown {
            None => {
                warnings.push(MatchWarning {
                    code: WarningCode::BreakdownMissing,
                    detail: format!(
                        "{} のチーム戦績（内訳項目）が取得されていません",
                        gc.as_str()
                    ),
                });
            }
            Some(bd) => {
                let sum = bd.pts_occupation
                    + bd.pts_kills
                    + bd.pts_objectives.unwrap_or(0)
                    + bd.pts_ko_loss;
                if sum != bd.breakdown_total {
                    warnings.push(MatchWarning {
                        code: WarningCode::BreakdownSumMismatch,
                        detail: format!(
                            "{} の内訳合計が一致しません（計算値 {} != 表示合計 {}）",
                            gc.as_str(),
                            sum,
                            bd.breakdown_total
                        ),
                    });
                }
                if bd.breakdown_total != team.score as i32 {
                    warnings.push(MatchWarning {
                        code: WarningCode::CardTotalMismatch,
                        detail: format!(
                            "{} の内訳合計({})とメイン画面スコア({})が一致しません",
                            gc.as_str(),
                            bd.breakdown_total,
                            team.score
                        ),
                    });
                }
            }
        }
    }

    // 3. Rank vs score order consistency (DRAW ties allowed: 1,1,3 or 1,2,2 or 1,1,1)
    if m.teams.len() == 3 {
        let mut sorted = m.teams.clone();
        sorted.sort_by_key(|t| std::cmp::Reverse(t.score));
        let mut expected_ranks = [1u8; 3];
        for i in 1..3 {
            if sorted[i].score == sorted[i - 1].score {
                expected_ranks[i] = expected_ranks[i - 1];
            } else {
                expected_ranks[i] = (i + 1) as u8;
            }
        }
        for (team, &exp_rank) in sorted.iter().zip(expected_ranks.iter()) {
            if team.rank != exp_rank {
                warnings.push(MatchWarning {
                    code: WarningCode::RankOrderInvalid,
                    detail: format!(
                        "{} の順位({})がスコア順({})と整合しません",
                        team.gc.as_str(),
                        team.rank,
                        exp_rank
                    ),
                });
            }
        }
    }

    // 4. Per-participant range / digit-shift outlier checks + global conservation
    let mut sum_k: u64 = 0;
    let mut sum_d: u64 = 0;
    let mut sum_dmg: u64 = 0;
    let mut sum_taken: u64 = 0;
    let mut range_violation = false;
    let mut unknown_job_count: usize = 0;

    for p in &m.participants {
        if p.job_id == JobId::Unknown {
            unknown_job_count += 1;
        }
        sum_k += p.kills as u64;
        sum_d += p.deaths as u64;
        sum_dmg += p.damage_to_players;
        sum_taken += p.damage_taken;

        if p.kills > 60
            || p.deaths > 40
            || p.assists > 150
            || p.damage_to_players > 15_000_000
            || p.damage_to_objects.is_some_and(|v| v > 15_000_000)
            || p.damage_taken > 15_000_000
            || p.healing > 15_000_000
            || p.occupations.is_some_and(|o| o > 50)
            || p.hold_time_sec.is_some_and(|h| h > 1200)
        {
            range_violation = true;
        }
    }

    if unknown_job_count > 0 {
        warnings.push(MatchWarning {
            code: WarningCode::UnknownJobDetected,
            detail: format!(
                "ジョブ未判別の参加者が{}名含まれているため統計サイトへ送信しません",
                unknown_job_count
            ),
        });
    }

    if range_violation {
        warnings.push(MatchWarning {
            code: WarningCode::ValueOutOfRange,
            detail: "異常な桁または妥当上限を超える数値が検出されました".to_string(),
        });
    }

    if m.participants.len() >= 24 {
        if sum_k > sum_d + 15 || sum_d > sum_k + 40 {
            warnings.push(MatchWarning {
                code: WarningCode::ConservationOutlier,
                detail: format!(
                    "総KO数({})と総デス数({})の乖離が許容範囲を超えています",
                    sum_k, sum_d
                ),
            });
        }
        if !m.rule_id.has_object_damage_in_conservation() && sum_taken > 0 {
            let ratio = sum_dmg as f64 / sum_taken as f64;
            if !(0.55..=1.65).contains(&ratio) {
                warnings.push(MatchWarning {
                    code: WarningCode::ConservationOutlier,
                    detail: format!(
                        "総与ダメージと総被ダメージの比率({:.2})が許容範囲外です",
                        ratio
                    ),
                });
            }
        }
    }

    VerificationReport {
        passed: warnings.is_empty(),
        warnings,
    }
}

/// Compute a deterministic, clock-independent, own-GC-independent SHA-256 match fingerprint
/// so multiple players submitting the same match are deduplicated reliably on the server.
pub fn compute_match_fingerprint(m: &FinalizedMatch) -> Option<String> {
    let mut hasher = Sha256::new();
    hasher.update(b"allaganeye-stats-fp-v1:");
    hasher.update(m.rule_id.as_str().as_bytes());
    hasher.update(b"|dur=");
    match m.duration_sec {
        Some(d) => hasher.update(d.to_string().as_bytes()),
        None => hasher.update(b"null"),
    }

    for gc in GrandCompany::ALL {
        let team = m.teams.iter().find(|t| t.gc == gc)?;
        let bd = team.breakdown.as_ref()?;
        let chunk = format!(
            "|{}:{}:{}:{}:{}:{}",
            gc.as_str(),
            team.score,
            bd.pts_occupation,
            bd.pts_kills,
            bd.pts_objectives
                .map(|v| v.to_string())
                .unwrap_or_else(|| "n".to_string()),
            bd.pts_ko_loss
        );
        hasher.update(chunk.as_bytes());
    }

    // Order-independent & is_self-independent participant multiset
    let mut tuples: Vec<String> = m
        .participants
        .iter()
        .map(|p| {
            format!(
                "{},{},{},{},{},{},{},{},{}",
                p.gc.as_str(),
                p.job_id.as_str(),
                p.kills,
                p.deaths,
                p.assists,
                p.damage_to_players,
                p.damage_to_objects
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "n".to_string()),
                p.damage_taken,
                p.healing
            )
        })
        .collect();
    tuples.sort();
    for t in tuples {
        hasher.update(b"|p=");
        hasher.update(t.as_bytes());
    }

    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{:02x}", b)).collect())
}
