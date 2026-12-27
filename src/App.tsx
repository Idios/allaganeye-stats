import { useCallback, useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { tauriBackend, type BackendApi } from './api';
import {
  ALL_JOBS,
  GC_LABELS,
  RULE_LABELS,
  type AppSettings,
  type AuthChallengeResponse,
  type AuthStatusDto,
  type BuildInfo,
  type MatchDetail,
  type MatchListItem,
  type MonitorStatusDto,
  type PersonalSummary,
  type PublicPatchesResponse,
  type PublicSummaryResponse,
  type RuleId,
} from './types';

type Tab = 'dashboard' | 'matches' | 'compare' | 'settings';

function formatDuration(sec: number | null): string {
  if (sec === null) return '未取得';
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${s.toString().padStart(2, '0')}`;
}

function formatNumber(n: number): string {
  return Math.round(n).toLocaleString('ja-JP');
}

function formatPct(v: number): string {
  return `${(v * 100).toFixed(1)}%`;
}

function formatMatchDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const mi = String(d.getMinutes()).padStart(2, '0');
  return `${yyyy}/${mm}/${dd} ${hh}:${mi}`;
}

function formatPctPointDiff(mine: number, pub: number): { text: string; cls: string } {
  const diffPt = (mine - pub) * 100;
  const sign = diffPt >= 0 ? '+' : '';
  const cls = diffPt > 0.05 ? 'diff-pos' : diffPt < -0.05 ? 'diff-neg' : 'hint-small';
  return { text: `${sign}${diffPt.toFixed(1)}%pt`, cls };
}

function formatRelDiff(
  mine: number,
  pub: number,
  lowerIsBetter = false,
): { text: string; cls: string } {
  if (pub <= 0) return { text: '-', cls: 'hint-small' };
  const pct = ((mine - pub) / pub) * 100;
  const sign = pct >= 0 ? '+' : '';
  const favorable = lowerIsBetter ? pct < -0.5 : pct > 0.5;
  const unfavorable = lowerIsBetter ? pct > 0.5 : pct < -0.5;
  const cls = favorable ? 'diff-pos' : unfavorable ? 'diff-neg' : 'hint-small';
  return { text: `${sign}${pct.toFixed(1)}%`, cls };
}

const MONITOR_STATE_LABELS: Record<MonitorStatusDto['state'], string> = {
  idle: 'リザルト待機中',
  in_match: '試合中（終了待ち）',
  result_detected: 'リザルト画面を検知',
  lite_saved: 'Lite 採取済み',
  full_collecting: 'Full 採取中',
};

export interface AppProps {
  backend?: BackendApi;
}

export function App({ backend = tauriBackend }: AppProps) {
  const [tab, setTab] = useState<Tab>('dashboard');
  const [buildInfo, setBuildInfo] = useState<BuildInfo>({
    version: '0.1.0',
    isDebugCaptureBuild: false,
    windowTitle: 'AllaganEye Stats',
  });
  const [monitor, setMonitor] = useState<MonitorStatusDto>({
    running: false,
    state: 'idle',
    captureMode: 'dxgi_dda',
    pendingOutboxCount: 0,
    heldUpgradeCount: 0,
  });
  const [settings, setSettings] = useState<AppSettings>({
    captureMode: 'dxgi_dda',
    uploadEnabled: false,
    privacyMaskEnabled: false,
    saveResultScreenshots: false,
    apiBaseUrl: 'https://flstats-api.allaganeye.cc',
    allowLocalMock: false,
  });
  const [auth, setAuth] = useState<AuthStatusDto>({
    authenticated: false,
    lodestoneId: null,
    regionVerified: null,
    verifiedAt: null,
  });
  const [matches, setMatches] = useState<MatchListItem[]>([]);
  const [selectedDetail, setSelectedDetail] = useState<MatchDetail | null>(null);
  const [personalSummary, setPersonalSummary] = useState<PersonalSummary | null>(null);
  const [patches, setPatches] = useState<PublicPatchesResponse | null>(null);
  const [publicSummary, setPublicSummary] = useState<PublicSummaryResponse | null>(null);
  const [comparePatch, setComparePatch] = useState<string>('');
  const [compareRule, setCompareRule] = useState<string>('all');
  const [compareJob, setCompareJob] = useState<string>('all');
  const [comparePersonal, setComparePersonal] = useState<PersonalSummary | null>(null);
  const [compareError, setCompareError] = useState<string | null>(null);

  // Match list filters
  const [patchFilter, setPatchFilter] = useState<string>('');
  const [ruleFilter, setRuleFilter] = useState<string>('');
  const [jobFilter, setJobFilter] = useState<string>('');
  const [modeFilter, setModeFilter] = useState<string>('');
  const [statusFilter, setStatusFilter] = useState<string>('');
  const [tagFilter, setTagFilter] = useState<string>('');

  // Tag / Memo local editor (OCR numeric stats are strictly read-only)
  const [memoInput, setMemoInput] = useState('');
  const [tagsInput, setTagsInput] = useState('');
  const [saveFeedback, setSaveFeedback] = useState<string | null>(null);

  // Lodestone Auth Wizard
  const [lodestoneInput, setLodestoneInput] = useState('');
  const [challenge, setChallenge] = useState<AuthChallengeResponse | null>(null);
  const [authMessage, setAuthMessage] = useState<string | null>(null);

  // Debug export (debug builds only)
  const [debugFolders, setDebugFolders] = useState<string[]>([]);
  const [debugFolderInput, setDebugFolderInput] = useState('');
  const [debugExportMsg, setDebugExportMsg] = useState<string | null>(null);
  const [outboxMsg, setOutboxMsg] = useState<string | null>(null);

  // Optional local result screenshots (default OFF)
  const [screenshotMap, setScreenshotMap] = useState<Record<string, string[]>>({});
  const [detailScreenshots, setDetailScreenshots] = useState<string[]>([]);
  const [screenshotMsg, setScreenshotMsg] = useState<string | null>(null);

  const refreshLiveRecords = useCallback(
    async (isDebug: boolean) => {
      try {
        const [mon, list, sum] = await Promise.all([
          backend.getMonitorStatus(),
          backend.listMatches(),
          backend.getPersonalSummary(),
        ]);
        setMonitor(mon);
        setMatches(list);
        setPersonalSummary(sum);
        if (backend.listScreenshotMap) {
          try {
            setScreenshotMap(await backend.listScreenshotMap());
          } catch {
            setScreenshotMap({});
          }
        }
        if (isDebug && backend.listDebugCaptures) {
          const folders = await backend.listDebugCaptures();
          setDebugFolders(folders);
          setDebugFolderInput((prev) => prev || folders[0] || '');
        }
      } catch {
        // ignore transient refresh error
      }
    },
    [backend],
  );

  useEffect(() => {
    let active = true;
    async function loadInitial() {
      try {
        const [bi, mon, cfg, au, list, sum] = await Promise.all([
          backend.getBuildInfo(),
          backend.getMonitorStatus(),
          backend.getSettings(),
          backend.getAuthStatus(),
          backend.listMatches(),
          backend.getPersonalSummary(),
        ]);
        if (!active) return;
        setBuildInfo(bi);
        setMonitor(mon);
        setSettings(cfg);
        setAuth(au);
        setMatches(list);
        setPersonalSummary(sum);
        setComparePersonal(sum);
        if (backend.listScreenshotMap) {
          try {
            const smap = await backend.listScreenshotMap();
            if (active) setScreenshotMap(smap);
          } catch {
            if (active) setScreenshotMap({});
          }
        }
        if (bi.isDebugCaptureBuild && backend.listDebugCaptures) {
          const folders = await backend.listDebugCaptures();
          if (active) {
            setDebugFolders(folders);
            if (folders.length > 0) setDebugFolderInput(folders[0]);
          }
        }
      } catch {
        // Safe offline/preview fallback
      }
      try {
        const p = await backend.fetchPublicPatches();
        if (!active) return;
        setPatches(p);
        setComparePatch(p.currentPatch);
        const pub = await backend.fetchPublicSummary(p.currentPatch, 'all');
        if (!active) return;
        setPublicSummary(pub);
        setCompareError(null);
      } catch {
        if (active)
          setCompareError('公開統計データを取得できませんでした（オフラインまたは未接続）');
      }
    }
    void loadInitial();
    return () => {
      active = false;
    };
  }, [backend]);

  useEffect(() => {
    if (!monitor.running) return;
    const id = window.setInterval(async () => {
      try {
        const st = await backend.getMonitorStatus();
        setMonitor(st);
      } catch {
        // ignore transient poll error
      }
    }, 2000);
    return () => window.clearInterval(id);
  }, [backend, monitor.running]);

  useEffect(() => {
    // Subscribe to backend match-recorded / outbox-flushed events when running inside Tauri
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return;
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    void (async () => {
      try {
        const un1 = await listen('match-recorded', () => {
          void refreshLiveRecords(buildInfo.isDebugCaptureBuild);
        });
        const un2 = await listen('outbox-flushed', () => {
          void refreshLiveRecords(buildInfo.isDebugCaptureBuild);
        });
        if (disposed) {
          un1();
          un2();
        } else {
          unlisteners.push(un1, un2);
        }
      } catch {
        // Non-Tauri test/preview environment
      }
    })();
    return () => {
      disposed = true;
      for (const un of unlisteners) un();
    };
  }, [buildInfo.isDebugCaptureBuild, refreshLiveRecords]);

  async function refreshCompare(nextPatch: string, nextRule: string, nextJob: string) {
    setComparePatch(nextPatch);
    setCompareRule(nextRule);
    setCompareJob(nextJob);
    const patch = nextPatch || patches?.currentPatch || '';
    try {
      const [pers, pub] = await Promise.all([
        backend.getPersonalSummary(
          undefined,
          nextRule === 'all' ? undefined : nextRule,
          nextJob === 'all' ? undefined : nextJob,
        ),
        backend.fetchPublicSummary(patch, nextRule),
      ]);
      setComparePersonal(pers);
      setPublicSummary(pub);
      setCompareError(null);
    } catch {
      setCompareError('公開統計データを取得できませんでした（キャッシュ未保存・オフライン）');
    }
  }

  async function openDetail(matchId: string) {
    const det = await backend.getMatchDetail(matchId);
    setSelectedDetail(det);
    setScreenshotMsg(null);
    if (det) {
      setMemoInput(det.memo);
      setTagsInput(det.tags.join(', '));
      setSaveFeedback(null);
      if (backend.getMatchScreenshots) {
        try {
          const files = await backend.getMatchScreenshots(matchId);
          setDetailScreenshots(files);
        } catch {
          setDetailScreenshots([]);
        }
      } else {
        setDetailScreenshots([]);
      }
    } else {
      setDetailScreenshots([]);
    }
  }

  function closeDetail() {
    setSelectedDetail(null);
    setDetailScreenshots([]);
    setScreenshotMsg(null);
  }

  async function handleSaveMemoTags() {
    if (!selectedDetail) return;
    const tags = tagsInput
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    await backend.updateMatchTagsMemo(selectedDetail.matchRecord.match_id, memoInput, tags);
    const refreshed = await backend.getMatchDetail(selectedDetail.matchRecord.match_id);
    setSelectedDetail(refreshed);
    setSaveFeedback('タグ・メモを保存しました');
  }

  async function toggleMonitoring() {
    const next = monitor.running ? await backend.stopMonitoring() : await backend.startMonitoring();
    setMonitor(next);
  }

  async function handleCaptureModeChange(mode: 'dxgi_dda' | 'wgc') {
    const next = { ...settings, captureMode: mode };
    const saved = await backend.updateSettings(next);
    setSettings(saved);
    if (monitor.running) {
      await backend.stopMonitoring();
      const restarted = await backend.startMonitoring();
      setMonitor(restarted);
    }
  }

  async function handleSwitchToWgcAndRestart() {
    if (monitor.running) {
      await backend.stopMonitoring();
    }
    const next = { ...settings, captureMode: 'wgc' as const };
    const saved = await backend.updateSettings(next);
    setSettings(saved);
    const restarted = await backend.startMonitoring();
    setMonitor(restarted);
  }

  async function handleSaveScreenshotsToggle(enabled: boolean) {
    const next = { ...settings, saveResultScreenshots: enabled };
    const saved = await backend.updateSettings(next);
    setSettings(saved);
    setScreenshotMsg(null);
  }

  async function handleOpenMatchScreenshot(matchId: string, fileName?: string) {
    if (!backend.openMatchScreenshot) return;
    setScreenshotMsg(null);
    try {
      await backend.openMatchScreenshot(matchId, fileName);
    } catch (e) {
      setScreenshotMsg(`画像を開けませんでした: ${String(e)}`);
    }
  }

  function renderScreenshotCell(matchId: string, prefix: 'dash' | 'list') {
    const shots = screenshotMap[matchId] ?? [];
    const resultFile = shots.find((f) => f.endsWith('_result.png'));
    const breakdownFile = shots.find((f) => f.endsWith('_breakdown.png'));
    return (
      <td className="nowrap" onClick={(e) => e.stopPropagation()}>
        {shots.length === 0 || !backend.openMatchScreenshot ? (
          <span className="hint-small">-</span>
        ) : !resultFile && !breakdownFile ? (
          <button
            className="btn-xs"
            onClick={() => void handleOpenMatchScreenshot(matchId, shots[0])}
          >
            画像
          </button>
        ) : (
          <>
            {resultFile && (
              <button
                className="btn-xs"
                data-testid={`open-${prefix}-result-${matchId}`}
                onClick={() => void handleOpenMatchScreenshot(matchId, resultFile)}
              >
                リザルト
              </button>
            )}
            {breakdownFile && (
              <button
                className="btn-xs"
                data-testid={`open-${prefix}-breakdown-${matchId}`}
                onClick={() => void handleOpenMatchScreenshot(matchId, breakdownFile)}
              >
                内訳
              </button>
            )}
          </>
        )}
      </td>
    );
  }

  async function handleOpenScreenshotsFolder(matchId?: string) {
    if (!backend.openScreenshotsFolder) return;
    setScreenshotMsg(null);
    try {
      await backend.openScreenshotsFolder(matchId);
    } catch (e) {
      setScreenshotMsg(`フォルダを開けませんでした: ${String(e)}`);
    }
  }

  async function handleUploadToggle(enabled: boolean) {
    if (enabled && !auth.authenticated) {
      setAuthMessage('送信を有効にするには先に Lodestone 認証を完了してください。');
      return;
    }
    const next = { ...settings, uploadEnabled: enabled };
    const saved = await backend.updateSettings(next);
    setSettings(saved);
  }

  async function handleRequestChallenge() {
    setAuthMessage(null);
    try {
      const ch = await backend.authRequestChallenge(lodestoneInput);
      setChallenge(ch);
    } catch (e) {
      setAuthMessage(String(e));
    }
  }

  async function handleVerifyChallenge() {
    if (!challenge) return;
    setAuthMessage(null);
    try {
      const status = await backend.authVerifyChallenge(
        challenge.challengeId,
        challenge.lodestoneId,
      );
      setAuth(status);
      setChallenge(null);
      setLodestoneInput('');
      setAuthMessage(
        '認証が完了しました。Lodestone 自己紹介欄のワンタイムコードは削除して問題ありません。',
      );
    } catch (e) {
      setAuthMessage(String(e));
    }
  }

  async function handleRevokeAuth() {
    const status = await backend.authRevoke();
    setAuth(status);
    setSettings((s) => ({ ...s, uploadEnabled: false }));
    setAuthMessage('統計サイトとの連携を解除しました。');
  }

  async function handleFlushOutbox() {
    if (!backend.flushOutbox) return;
    setOutboxMsg(null);
    try {
      const report = await backend.flushOutbox();
      if (report.unauthorized) {
        setOutboxMsg('再送には Lodestone 認証が必要です。設定画面から再認証してください。');
      } else {
        setOutboxMsg(
          `再送処理完了（送信: ${report.sent}件 / 重複済: ${report.deduplicated}件 / 再試行待ち: ${report.retriedLater}件）`,
        );
      }
      await refreshLiveRecords(buildInfo.isDebugCaptureBuild);
    } catch (e) {
      setOutboxMsg(`再送エラー: ${String(e)}`);
    }
  }

  async function handleDebugExport() {
    if (!backend.exportDebugBundle) return;
    try {
      const zipPath = await backend.exportDebugBundle(debugFolderInput.trim());
      setDebugExportMsg(`ZIP出力完了: ${zipPath}`);
    } catch (e) {
      setDebugExportMsg(`出力エラー: ${String(e)}`);
    }
  }

  const availablePatches = Array.from(
    new Set([
      ...(patches?.patches.map((p) => p.patch) ?? []),
      ...matches.map((m) => m.patchVersion).filter((p): p is string => Boolean(p)),
    ]),
  );

  const filteredMatches = matches.filter((m) => {
    if (patchFilter && m.patchVersion !== patchFilter) return false;
    if (ruleFilter && m.ruleId !== ruleFilter) return false;
    if (jobFilter && m.selfJobId !== jobFilter) return false;
    if (modeFilter && m.collectionMode !== modeFilter) return false;
    if (statusFilter && m.validationStatus !== statusFilter) return false;
    if (tagFilter.trim()) {
      const q = tagFilter.trim().toLowerCase();
      if (!m.tags.some((t) => t.toLowerCase().includes(q))) return false;
    }
    return true;
  });

  // Aggregate personal per-job summary for Compare view (filtered by compareRule)
  const personalByJob = (() => {
    const map = new Map<
      string,
      {
        jobId: string;
        matches: number;
        wins: number;
        kills: number;
        deaths: number;
        assists: number;
        dmgPlayers: number;
        dmgTaken: number;
        healing: number;
      }
    >();
    for (const m of matches) {
      if (compareRule !== 'all' && m.ruleId !== compareRule) continue;
      const cur = map.get(m.selfJobId) ?? {
        jobId: m.selfJobId,
        matches: 0,
        wins: 0,
        kills: 0,
        deaths: 0,
        assists: 0,
        dmgPlayers: 0,
        dmgTaken: 0,
        healing: 0,
      };
      cur.matches += 1;
      if (m.ownRank === 1) cur.wins += 1;
      cur.kills += m.selfKills;
      cur.deaths += m.selfDeaths;
      cur.assists += m.selfAssists;
      cur.dmgPlayers += m.selfDamageToPlayers;
      cur.dmgTaken += m.selfDamageTaken;
      cur.healing += m.selfHealing;
      map.set(m.selfJobId, cur);
    }
    return Array.from(map.values()).sort((a, b) => b.matches - a.matches);
  })();

  const activeComparePublic = (() => {
    if (!publicSummary) return null;
    if (compareJob === 'all') {
      if (publicSummary.sampleMatches === 0) return null;
      return {
        label: '全体平均（公開統計）',
        sampleLabel: `サンプル ${publicSummary.sampleMatches} 試合`,
        stats: publicSummary.overall,
      };
    }
    const jobRow = publicSummary.byJob.find((j) => j.jobId === compareJob);
    if (!jobRow || jobRow.sampleRows === 0) return null;
    return {
      label: `${compareJob} 平均（公開統計）`,
      sampleLabel: `サンプル ${jobRow.sampleRows} 件`,
      stats: jobRow,
    };
  })();

  const activeComparePersonal = comparePersonal ?? personalSummary;

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <h1>AllaganEye Stats</h1>
          <span className="version">v{buildInfo.version}</span>
          {buildInfo.isDebugCaptureBuild && (
            <span className="badge badge-debug" data-testid="debug-badge">
              [DEBUG]
            </span>
          )}
        </div>

        <nav className="nav">
          <button
            className={tab === 'dashboard' ? 'active' : ''}
            onClick={() => {
              closeDetail();
              setTab('dashboard');
            }}
          >
            ダッシュボード
          </button>
          <button
            className={tab === 'matches' ? 'active' : ''}
            onClick={() => {
              closeDetail();
              setTab('matches');
            }}
          >
            戦績一覧
          </button>
          <button
            className={tab === 'compare' ? 'active' : ''}
            onClick={() => {
              closeDetail();
              setTab('compare');
            }}
          >
            統計・全体比較
          </button>
          <button
            className={tab === 'settings' ? 'active' : ''}
            onClick={() => {
              closeDetail();
              setTab('settings');
            }}
          >
            設定・統計サイト連携
          </button>
        </nav>

        <div className="monitor-box">
          <div className="monitor-status">
            状態:{' '}
            <strong>{monitor.running ? MONITOR_STATE_LABELS[monitor.state] : '採取停止中'}</strong>
          </div>
          {monitor.lastError && <p className="hint-small">{monitor.lastError}</p>}
          <button className="btn-primary btn-capture" onClick={toggleMonitoring}>
            <span className="nowrap">フロントラインの</span>
            <br />
            <span className="nowrap">
              {monitor.running ? 'リザルト画面の採取を停止' : 'リザルト画面の採取を開始'}
            </span>
          </button>
        </div>
      </aside>

      <main className="main-area">
        <header className="topbar">
          <div className="topbar-left">
            <span className="pill">現行パッチ: {patches?.currentPatch ?? '未取得'}</span>
            <span className="pill">
              {auth.authenticated
                ? settings.uploadEnabled
                  ? '統計サイト連携済み・送信ON'
                  : '連携済み・送信OFF'
                : '未連携（ローカル利用）'}
            </span>
          </div>
        </header>

        {monitor.advisory && (
          <div className="banner banner-warn advisory-banner" data-testid="capture-advisory-banner">
            <div>
              <strong>
                {monitor.advisory.code === 'EXCLUSIVE_FULLSCREEN'
                  ? 'FF14 がフルスクリーンモードで動作しています（非対応）'
                  : '画面キャプチャの警告'}
              </strong>
              <p className="advisory-text">{monitor.advisory.message}</p>
            </div>
            {monitor.advisory.suggestSwitchToWgc && (
              <button
                className="btn-primary nowrap"
                data-testid="switch-wgc-button"
                onClick={() => void handleSwitchToWgcAndRestart()}
              >
                WGC へ切り替えて採取を再開
              </button>
            )}
          </div>
        )}

        {monitor.heldUpgradeCount > 0 && (
          <div className="banner banner-warn">
            クライアントの更新が必要です。最新版へアップデートしてください。
          </div>
        )}

        {monitor.pendingOutboxCount > 0 && (
          <div className="banner banner-info advisory-banner" data-testid="pending-outbox-banner">
            <div>
              <strong>未送信データがあります（{monitor.pendingOutboxCount}件）</strong>
              {outboxMsg && <p className="advisory-text">{outboxMsg}</p>}
            </div>
            {backend.flushOutbox && (
              <button
                className="btn-secondary nowrap"
                data-testid="flush-outbox-button"
                onClick={() => void handleFlushOutbox()}
              >
                未送信データを再送
              </button>
            )}
          </div>
        )}

        {selectedDetail ? (
          <section className="panel" data-testid="match-detail-view">
            <button className="btn-link" onClick={closeDetail}>
              ← 一覧へ戻る
            </button>
            <h2>
              {RULE_LABELS[selectedDetail.matchRecord.rule_id]} —{' '}
              {selectedDetail.matchRecord.own_rank}位（
              {GC_LABELS[selectedDetail.matchRecord.own_gc]}）
            </h2>
            <p className="meta-row">
              記録日時:{' '}
              <strong>{formatMatchDateTime(selectedDetail.matchRecord.recorded_at)}</strong> /
              収集モード:{' '}
              <strong>{selectedDetail.matchRecord.collection_mode.toUpperCase()}</strong> /
              試合時間: {formatDuration(selectedDetail.matchRecord.duration_sec)} / 送信状態:{' '}
              <strong>
                {selectedDetail.uploadStatus ?? '統計サイトへ未送信（ローカル記録のみ）'}
              </strong>
            </p>

            {selectedDetail.matchRecord.validation_status === 'warning' && (
              <div className="banner banner-warn" data-testid="warning-banner">
                <strong>警告付きローカル記録（統計サイトへ未送信）</strong>
                <p>
                  自動検算またはスクロール連続性検証を通過できなかったため、ローカルにのみ記録されています。
                </p>
                <ul>
                  {selectedDetail.matchRecord.warnings.map((w, i) => (
                    <li key={i}>
                      <code>{w.code}</code>: {w.detail}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            <div className="cards-3">
              {selectedDetail.matchRecord.teams.map((t) => (
                <div key={t.gc} className={`card gc-${t.gc}`}>
                  <h3>
                    {GC_LABELS[t.gc]} ({t.rank}位)
                  </h3>
                  <div className="score-big">
                    {t.score} / {t.score_max}
                  </div>
                  {t.breakdown && (
                    <div className="breakdown-small">
                      占拠 +{t.breakdown.pts_occupation} / 撃破 +{t.breakdown.pts_kills}
                      {t.breakdown.pts_objectives !== null
                        ? ` / 目標 +${t.breakdown.pts_objectives}`
                        : ''}{' '}
                      / 損失 {t.breakdown.pts_ko_loss}
                    </div>
                  )}
                </div>
              ))}
            </div>

            <div className="card">
              <h3>参加者戦績（{selectedDetail.matchRecord.participants.length}名）</h3>
              <table className="data-table">
                <thead>
                  <tr>
                    <th>#</th>
                    <th>GC</th>
                    <th>ジョブ</th>
                    <th>K/D/A</th>
                    <th>与ダメージ</th>
                    {selectedDetail.matchRecord.rule_id === 'shatter' && (
                      <th>オブジェクト与ダメ</th>
                    )}
                    <th>総被ダメ</th>
                    <th>総与ヒール</th>
                  </tr>
                </thead>
                <tbody>
                  {selectedDetail.matchRecord.participants.map((p) => (
                    <tr key={p.participant_idx} className={p.is_self ? 'row-self' : ''}>
                      <td>{p.is_self ? 'YOU' : `#${p.participant_idx + 1}`}</td>
                      <td>{GC_LABELS[p.gc]}</td>
                      <td>{p.job_id}</td>
                      <td>
                        {p.kills}/{p.deaths}/{p.assists}
                      </td>
                      <td>{formatNumber(p.damage_to_players)}</td>
                      {selectedDetail.matchRecord.rule_id === 'shatter' && (
                        <td>
                          {p.damage_to_objects !== null ? formatNumber(p.damage_to_objects) : '-'}
                        </td>
                      )}
                      <td>{formatNumber(p.damage_taken)}</td>
                      <td>{formatNumber(p.healing)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            {detailScreenshots.length > 0 && (
              <div className="card" data-testid="match-screenshots-section">
                <h3>スクリーンショット保存先</h3>
                <div className="inline-row">
                  {(() => {
                    const resultFile = detailScreenshots.find((f) => f.endsWith('_result.png'));
                    const breakdownFile = detailScreenshots.find((f) =>
                      f.endsWith('_breakdown.png'),
                    );
                    return (
                      <>
                        {resultFile && backend.openMatchScreenshot && (
                          <button
                            className="btn-secondary"
                            data-testid="open-detail-result-button"
                            onClick={() =>
                              void handleOpenMatchScreenshot(
                                selectedDetail.matchRecord.match_id,
                                resultFile,
                              )
                            }
                          >
                            リザルト画像を開く
                          </button>
                        )}
                        {breakdownFile && backend.openMatchScreenshot && (
                          <button
                            className="btn-secondary"
                            data-testid="open-detail-breakdown-button"
                            onClick={() =>
                              void handleOpenMatchScreenshot(
                                selectedDetail.matchRecord.match_id,
                                breakdownFile,
                              )
                            }
                          >
                            内訳画像を開く
                          </button>
                        )}
                      </>
                    );
                  })()}
                  {backend.openScreenshotsFolder && (
                    <button
                      className="btn-secondary"
                      data-testid="open-match-screenshots-button"
                      onClick={() =>
                        void handleOpenScreenshotsFolder(selectedDetail.matchRecord.match_id)
                      }
                    >
                      フォルダを開く
                    </button>
                  )}
                </div>
                {screenshotMsg && <p className="hint-small">{screenshotMsg}</p>}
              </div>
            )}

            <div className="card">
              <h3>タグ・メモ</h3>
              <label className="field">
                <span>タグ（カンマ区切り）</span>
                <input
                  value={tagsInput}
                  onChange={(e) => setTagsInput(e.target.value)}
                  placeholder="例: 固定, 調子良い"
                />
              </label>
              <label className="field">
                <span>メモ</span>
                <textarea
                  rows={3}
                  value={memoInput}
                  onChange={(e) => setMemoInput(e.target.value)}
                />
              </label>
              <button className="btn-primary" onClick={handleSaveMemoTags}>
                タグ・メモを保存
              </button>
              {saveFeedback && <p className="hint-small">{saveFeedback}</p>}
            </div>
          </section>
        ) : tab === 'dashboard' ? (
          <section className="panel">
            <h2>ダッシュボード</h2>
            <div className="cards-4">
              <div className="card">
                <span className="kpi-label">記録試合数</span>
                <strong className="kpi-val">{personalSummary?.totalMatches ?? 0}</strong>
                <span className="hint-small">
                  Full: {personalSummary?.fullMatches ?? 0} / Lite:{' '}
                  {personalSummary?.liteMatches ?? 0}
                </span>
              </div>
              <div className="card">
                <span className="kpi-label">勝率（1位率）</span>
                <strong className="kpi-val">
                  {personalSummary ? formatPct(personalSummary.winRate) : '-'}
                </strong>
              </div>
              <div className="card">
                <span className="kpi-label">平均 K / D / A</span>
                <strong className="kpi-val">
                  {personalSummary
                    ? `${personalSummary.avgKills.toFixed(1)} / ${personalSummary.avgDeaths.toFixed(1)} / ${personalSummary.avgAssists.toFixed(1)}`
                    : '-'}
                </strong>
              </div>
              <div className="card">
                <span className="kpi-label">平均与ダメージ</span>
                <strong className="kpi-val">
                  {personalSummary ? formatNumber(personalSummary.avgDamageToPlayers) : '-'}
                </strong>
              </div>
            </div>

            <div className="card">
              <h3>直近の試合</h3>
              {matches.length === 0 ? (
                <p className="hint-small">
                  まだ試合が記録されていません。起動時から自動でリザルト画面を待機しているため、このままフロントラインをプレイしてください。
                </p>
              ) : (
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>日時</th>
                      <th>ルール</th>
                      <th>ジョブ</th>
                      <th>順位</th>
                      <th>K/D/A</th>
                      <th>収集</th>
                      <th>状態</th>
                      <th>スクショ</th>
                    </tr>
                  </thead>
                  <tbody>
                    {matches.slice(0, 5).map((m) => (
                      <tr
                        key={m.matchId}
                        className="clickable"
                        onClick={() => openDetail(m.matchId)}
                      >
                        <td className="nowrap">{formatMatchDateTime(m.recordedAt)}</td>
                        <td>{RULE_LABELS[m.ruleId]}</td>
                        <td>{m.selfJobId}</td>
                        <td>{m.ownRank}位</td>
                        <td>
                          {m.selfKills}/{m.selfDeaths}/{m.selfAssists}
                        </td>
                        <td>{m.collectionMode.toUpperCase()}</td>
                        <td>
                          {m.validationStatus === 'warning' ? (
                            <span className="badge badge-warn">警告あり・未送信</span>
                          ) : m.validationStatus === 'verified' ? (
                            <span className="badge badge-ok">検算済</span>
                          ) : (
                            <span className="badge">ローカルのみ</span>
                          )}
                        </td>
                        {renderScreenshotCell(m.matchId, 'dash')}
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {screenshotMsg && <p className="hint-small">{screenshotMsg}</p>}
            </div>
          </section>
        ) : tab === 'matches' ? (
          <section className="panel">
            <h2>戦績一覧</h2>
            <div className="filter-bar">
              <select
                aria-label="パッチフィルタ"
                value={patchFilter}
                onChange={(e) => setPatchFilter(e.target.value)}
              >
                <option value="">全パッチ</option>
                {availablePatches.map((p) => (
                  <option key={p} value={p}>
                    Patch {p}
                  </option>
                ))}
              </select>
              <select
                aria-label="ルールフィルタ"
                value={ruleFilter}
                onChange={(e) => setRuleFilter(e.target.value)}
              >
                <option value="">全ルール</option>
                {(Object.keys(RULE_LABELS) as RuleId[]).map((r) => (
                  <option key={r} value={r}>
                    {RULE_LABELS[r]}
                  </option>
                ))}
              </select>
              <select
                aria-label="ジョブフィルタ"
                value={jobFilter}
                onChange={(e) => setJobFilter(e.target.value)}
              >
                <option value="">全ジョブ</option>
                {ALL_JOBS.map((j) => (
                  <option key={j} value={j}>
                    {j}
                  </option>
                ))}
              </select>
              <select
                aria-label="収集モードフィルタ"
                value={modeFilter}
                onChange={(e) => setModeFilter(e.target.value)}
              >
                <option value="">全収集モード</option>
                <option value="full">Full</option>
                <option value="lite">Lite</option>
              </select>
              <select
                aria-label="ステータスフィルタ"
                value={statusFilter}
                onChange={(e) => setStatusFilter(e.target.value)}
              >
                <option value="">全ステータス</option>
                <option value="verified">検算済</option>
                <option value="warning">警告あり</option>
                <option value="lite_only">Liteのみ</option>
              </select>
              <input
                aria-label="タグ検索"
                value={tagFilter}
                onChange={(e) => setTagFilter(e.target.value)}
                placeholder="タグで検索"
              />
            </div>
            <table className="data-table">
              <thead>
                <tr>
                  <th>日時</th>
                  <th>ルール</th>
                  <th>ジョブ</th>
                  <th>順位</th>
                  <th>K/D/A</th>
                  <th>与ダメージ</th>
                  <th>収集</th>
                  <th>状態</th>
                  <th>タグ</th>
                  <th>スクショ</th>
                </tr>
              </thead>
              <tbody>
                {filteredMatches.map((m) => (
                  <tr key={m.matchId} className="clickable" onClick={() => openDetail(m.matchId)}>
                    <td className="nowrap">{formatMatchDateTime(m.recordedAt)}</td>
                    <td>{RULE_LABELS[m.ruleId]}</td>
                    <td>{m.selfJobId}</td>
                    <td>{m.ownRank}位</td>
                    <td>
                      {m.selfKills}/{m.selfDeaths}/{m.selfAssists}
                    </td>
                    <td>{formatNumber(m.selfDamageToPlayers)}</td>
                    <td>{m.collectionMode.toUpperCase()}</td>
                    <td>
                      {m.validationStatus === 'warning' ? (
                        <span className="badge badge-warn">警告あり・未送信</span>
                      ) : m.validationStatus === 'verified' ? (
                        <span className="badge badge-ok">検算済</span>
                      ) : (
                        <span className="badge">Lite</span>
                      )}
                    </td>
                    <td>
                      {m.tags.map((t) => (
                        <span key={t} className="tag-chip">
                          {t}
                        </span>
                      ))}
                    </td>
                    {renderScreenshotCell(m.matchId, 'list')}
                  </tr>
                ))}
              </tbody>
            </table>
            {screenshotMsg && <p className="hint-small">{screenshotMsg}</p>}
          </section>
        ) : tab === 'compare' ? (
          <section className="panel" data-testid="compare-view">
            <h2>統計・全体比較</h2>
            <div className="banner banner-info">
              戦績データを送信しない・未認証の状態でも、FF14 フロントライン統計サイト（
              https://flstats.allaganeye.cc
              ）の公開集計データと自分の戦績を比較できます（公開集計データは概ね1時間ごとに更新されます）。
            </div>
            <div className="filter-bar">
              <select
                aria-label="比較パッチ"
                value={comparePatch}
                onChange={(e) => void refreshCompare(e.target.value, compareRule, compareJob)}
              >
                {(patches?.patches ?? []).map((p) => (
                  <option key={p.patch} value={p.patch}>
                    Patch {p.patch}
                  </option>
                ))}
                {!patches?.patches.length && <option value={comparePatch || ''}>現行パッチ</option>}
              </select>
              <select
                aria-label="比較ルール"
                value={compareRule}
                onChange={(e) => void refreshCompare(comparePatch, e.target.value, compareJob)}
              >
                <option value="all">全ルール合計</option>
                {(Object.keys(RULE_LABELS) as RuleId[]).map((r) => (
                  <option key={r} value={r}>
                    {RULE_LABELS[r]}
                  </option>
                ))}
              </select>
              <select
                aria-label="比較ジョブ"
                value={compareJob}
                onChange={(e) => void refreshCompare(comparePatch, compareRule, e.target.value)}
              >
                <option value="all">全ジョブ</option>
                {ALL_JOBS.map((j) => (
                  <option key={j} value={j}>
                    {j}
                  </option>
                ))}
              </select>
              <button
                className="btn-secondary"
                onClick={() => void refreshCompare(comparePatch, compareRule, compareJob)}
              >
                公開統計を再取得
              </button>
            </div>

            {compareError && <div className="banner banner-warn">{compareError}</div>}

            {publicSummary && activeComparePersonal && (
              <div className="card">
                <h3>
                  あなたの平均 vs {activeComparePublic?.label ?? '全体平均（公開統計）'}（Patch{' '}
                  {publicSummary.patch || '未取得'} /{' '}
                  {activeComparePublic?.sampleLabel ??
                    `サンプル ${publicSummary.sampleMatches} 試合`}
                  ）
                </h3>
                <p className="hint-small">
                  公開統計最終更新: {formatMatchDateTime(publicSummary.updatedAt)} /
                  あなたの集計試合数: {activeComparePersonal.totalMatches} 試合
                </p>
                {!activeComparePublic ? (
                  <p className="hint-small" data-testid="compare-insufficient-data">
                    データ不足のため、このルール・パッチ・ジョブの公開集計はまだ表示対象外です。
                  </p>
                ) : (
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th>指標</th>
                        <th>あなた</th>
                        <th>{activeComparePublic.label}</th>
                        <th>差分</th>
                      </tr>
                    </thead>
                    <tbody>
                      {(() => {
                        const mine = activeComparePersonal;
                        const pub = activeComparePublic.stats;
                        const winDiff = formatPctPointDiff(mine.winRate, pub.winRate);
                        const kDiff = formatRelDiff(mine.avgKills, pub.avgKills);
                        const dDiff = formatRelDiff(mine.avgDeaths, pub.avgDeaths, true);
                        const aDiff = formatRelDiff(mine.avgAssists, pub.avgAssists);
                        const dmgDiff = formatRelDiff(
                          mine.avgDamageToPlayers,
                          pub.avgDamageToPlayers,
                        );
                        const takenDiff = formatRelDiff(
                          mine.avgDamageTaken,
                          pub.avgDamageTaken,
                          true,
                        );
                        const healDiff = formatRelDiff(mine.avgHealing, pub.avgHealing);
                        return (
                          <>
                            <tr>
                              <td>勝率（1位率）</td>
                              <td>{formatPct(mine.winRate)}</td>
                              <td>{formatPct(pub.winRate)}</td>
                              <td className={winDiff.cls}>{winDiff.text}</td>
                            </tr>
                            <tr>
                              <td>平均 K（撃破）</td>
                              <td>{mine.avgKills.toFixed(1)}</td>
                              <td>{pub.avgKills.toFixed(1)}</td>
                              <td className={kDiff.cls}>{kDiff.text}</td>
                            </tr>
                            <tr>
                              <td>平均 D（被撃破）</td>
                              <td>{mine.avgDeaths.toFixed(1)}</td>
                              <td>{pub.avgDeaths.toFixed(1)}</td>
                              <td className={dDiff.cls}>{dDiff.text}</td>
                            </tr>
                            <tr>
                              <td>平均 A（アシスト）</td>
                              <td>{mine.avgAssists.toFixed(1)}</td>
                              <td>{pub.avgAssists.toFixed(1)}</td>
                              <td className={aDiff.cls}>{aDiff.text}</td>
                            </tr>
                            <tr>
                              <td>平均与ダメージ</td>
                              <td>{formatNumber(mine.avgDamageToPlayers)}</td>
                              <td>{formatNumber(pub.avgDamageToPlayers)}</td>
                              <td className={dmgDiff.cls}>{dmgDiff.text}</td>
                            </tr>
                            {compareRule === 'shatter' && pub.avgDamageToObjects !== null && (
                              <tr>
                                <td>平均オブジェクト与ダメージ</td>
                                <td>
                                  {mine.avgDamageToObjects !== null
                                    ? formatNumber(mine.avgDamageToObjects)
                                    : '-'}
                                </td>
                                <td>{formatNumber(pub.avgDamageToObjects)}</td>
                                <td
                                  className={
                                    mine.avgDamageToObjects !== null
                                      ? formatRelDiff(
                                          mine.avgDamageToObjects,
                                          pub.avgDamageToObjects,
                                        ).cls
                                      : 'hint-small'
                                  }
                                >
                                  {mine.avgDamageToObjects !== null
                                    ? formatRelDiff(mine.avgDamageToObjects, pub.avgDamageToObjects)
                                        .text
                                    : '-'}
                                </td>
                              </tr>
                            )}
                            <tr>
                              <td>平均総被ダメージ</td>
                              <td>{formatNumber(mine.avgDamageTaken)}</td>
                              <td>{formatNumber(pub.avgDamageTaken)}</td>
                              <td className={takenDiff.cls}>{takenDiff.text}</td>
                            </tr>
                            <tr>
                              <td>平均総与ヒール</td>
                              <td>{formatNumber(mine.avgHealing)}</td>
                              <td>{formatNumber(pub.avgHealing)}</td>
                              <td className={healDiff.cls}>{healDiff.text}</td>
                            </tr>
                          </>
                        );
                      })()}
                    </tbody>
                  </table>
                )}
              </div>
            )}

            <div className="card" data-testid="personal-by-job-card">
              <h3>自分のジョブ別個人統計</h3>
              {personalByJob.length === 0 ? (
                <p className="hint-small">該当する個人戦績データがありません。</p>
              ) : (
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>ジョブ</th>
                      <th>試合数</th>
                      <th>勝率</th>
                      <th>平均 K/D/A</th>
                      <th>平均与ダメージ</th>
                      <th>平均総被ダメ</th>
                      <th>平均総与ヒール</th>
                    </tr>
                  </thead>
                  <tbody>
                    {personalByJob.map((j) => (
                      <tr key={j.jobId}>
                        <td>{j.jobId}</td>
                        <td>{j.matches}</td>
                        <td>{formatPct(j.wins / j.matches)}</td>
                        <td>
                          {(j.kills / j.matches).toFixed(1)} / {(j.deaths / j.matches).toFixed(1)} /{' '}
                          {(j.assists / j.matches).toFixed(1)}
                        </td>
                        <td>{formatNumber(j.dmgPlayers / j.matches)}</td>
                        <td>{formatNumber(j.dmgTaken / j.matches)}</td>
                        <td>{formatNumber(j.healing / j.matches)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </section>
        ) : (
          <section className="panel" data-testid="settings-view">
            <h2>設定・統計サイト連携</h2>

            <div className="card">
              <h3>統計サイトへの匿名戦績送信</h3>
              <label className="radio-row">
                <input
                  type="checkbox"
                  checked={settings.uploadEnabled}
                  onChange={(e) => void handleUploadToggle(e.target.checked)}
                />
                <span>検算通過済みの Full 戦績データを自動送信する</span>
              </label>

              {auth.authenticated ? (
                <div className="auth-box" data-testid="auth-connected-box">
                  <p>統計サイト連携済み（認証済み）</p>
                  <button className="btn-danger" onClick={() => void handleRevokeAuth()}>
                    連携を解除する
                  </button>
                </div>
              ) : (
                <div className="auth-box">
                  <p className="hint-small">
                    Lodestone
                    から「マイメニュー」→「マイキャラクター」を開いた時に、ブラウザのアドレスバーに表示される数値を入力してください（例：4424072）。
                  </p>
                  <div className="inline-row">
                    <input
                      className="input-lodestone"
                      value={lodestoneInput}
                      onChange={(e) => setLodestoneInput(e.target.value)}
                      placeholder="Lodestone ID（例：4424072）"
                      aria-label="Lodestone ID"
                    />
                    <button className="btn-primary" onClick={() => void handleRequestChallenge()}>
                      ワンタイムコード発行
                    </button>
                  </div>
                  {challenge && (
                    <div className="challenge-box">
                      <p>
                        以下のコードを Lodestone 自己紹介欄に貼り付けてから検証してください:
                        <code className="code-highlight">{challenge.oneTimeCode}</code>
                      </p>
                      <button className="btn-primary" onClick={() => void handleVerifyChallenge()}>
                        認証を検証する
                      </button>
                    </div>
                  )}
                </div>
              )}
              {authMessage && <p className="hint-small">{authMessage}</p>}
            </div>

            <div className="card">
              <h3>画面キャプチャ方式</h3>
              <p className="hint-small">
                <strong>基本は「DXGI Desktop Duplication」のままで問題ありません。</strong>
                FF14 の画面モードは<strong>仮想フルスクリーン</strong>または
                <strong>ウィンドウモード</strong>にしてください（排他フルスクリーンは非対応）。
              </p>
              <label className="radio-row">
                <input
                  type="radio"
                  name="captureMode"
                  checked={settings.captureMode === 'dxgi_dda'}
                  onChange={() => void handleCaptureModeChange('dxgi_dda')}
                />
                <span>
                  <strong>DXGI Desktop Duplication（基本・推奨）</strong> —
                  低負荷で動作します。OBS「ゲームキャプチャ」との併用にも最適です。
                </span>
              </label>
              <label className="radio-row">
                <input
                  type="radio"
                  name="captureMode"
                  checked={settings.captureMode === 'wgc'}
                  onChange={() => void handleCaptureModeChange('wgc')}
                />
                <span>
                  <strong>Windows.Graphics.Capture（WGC・切替用）</strong> —
                  下記の環境・用途に当てはまる場合のみ切り替えてください。
                </span>
              </label>
              <ul className="guide-list">
                <li>
                  シングルモニター＋FF14 ウィンドウモードで、Discord やブラウザ等を FF14
                  の上に重ねながら使う場合
                </li>
                <li>
                  画面上部に「画面キャプチャの警告」（「DXGI
                  でゲーム画面を読み取れていません」等）が表示された場合（ノートPCのマルチGPU構成や他ソフト競合など。バナー内のボタンからワンクリックで切替可能）
                </li>
              </ul>
            </div>

            <div className="card" data-testid="screenshot-settings-card">
              <h3>リザルト画面のスクリーンショット保存</h3>
              <label className="radio-row">
                <input
                  type="checkbox"
                  checked={settings.saveResultScreenshots}
                  onChange={(e) => void handleSaveScreenshotsToggle(e.target.checked)}
                />
                <span>リザルト画面を画像（PNG）で自動保存する（既定 OFF）</span>
              </label>
              <p className="hint-small">
                ON にすると、試合終了時のリザルト画面（メイン 1 枚＋「i」内訳表示時 1
                枚）をツール同階層の <code>screenshots/</code>
                フォルダへ自動保存します。保存された画像はローカル専用で、統計サイトへ送信されることはありません（他プレイヤー名も映り込むため、SNS
                等へ共有する際はご自身でご配慮ください）。
              </p>
              {backend.openScreenshotsFolder && (
                <div className="inline-row">
                  <button
                    className="btn-secondary"
                    data-testid="open-screenshots-folder-button"
                    onClick={() => void handleOpenScreenshotsFolder()}
                  >
                    screenshots フォルダを開く
                  </button>
                </div>
              )}
              {screenshotMsg && <p className="hint-small">{screenshotMsg}</p>}
            </div>

            {buildInfo.isDebugCaptureBuild && (
              <div className="card card-debug" data-testid="debug-export-section">
                <h3>[DEBUG] 実機評価データ採取バンドル出力</h3>
                <div className="inline-row">
                  <input
                    className="input-lodestone"
                    value={debugFolderInput}
                    onChange={(e) => setDebugFolderInput(e.target.value)}
                    placeholder="採取フォルダ名（例: 20261224_120000_abcd1234）"
                  />
                  <button className="btn-secondary" onClick={() => void handleDebugExport()}>
                    ZIP出力
                  </button>
                </div>
                {debugFolders.length > 0 && (
                  <p className="hint-small">採取済み: {debugFolders.slice(0, 5).join(', ')}</p>
                )}
                {debugExportMsg && <p className="hint-small">{debugExportMsg}</p>}
              </div>
            )}
          </section>
        )}
      </main>
    </div>
  );
}
export default App;
