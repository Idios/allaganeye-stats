import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { App } from './App';
import type { BackendApi } from './api';

function makeMockBackend(isDebug = false): BackendApi {
  let settings = {
    captureMode: 'dxgi_dda' as const,
    uploadEnabled: false,
    privacyMaskEnabled: false,
    saveResultScreenshots: false,
    apiBaseUrl: 'https://flstats-api.allaganeye.cc',
    allowLocalMock: false,
  };
  let auth = {
    authenticated: false,
    lodestoneId: null as string | null,
    regionVerified: null as string | null,
    verifiedAt: null as string | null,
  };

  return {
    getBuildInfo: vi.fn(async () => ({
      version: '0.1.0',
      isDebugCaptureBuild: isDebug,
      windowTitle: isDebug ? '[DEBUG] AllaganEye Stats' : 'AllaganEye Stats',
    })),
    getMonitorStatus: vi.fn(async () => ({
      running: false,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
    })),
    startMonitoring: vi.fn(async () => ({
      running: true,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
    })),
    stopMonitoring: vi.fn(async () => ({
      running: false,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
    })),
    listMatches: vi.fn(async () => [
      {
        matchId: 'm-warn-1',
        recordedAt: '2026-12-24T12:00:00Z',
        durationSec: 868,
        patchVersion: '7.4',
        ruleId: 'secure' as const,
        collectionMode: 'full' as const,
        validationStatus: 'warning' as const,
        ownGc: 'maelstrom' as const,
        ownRank: 2,
        isDraw: false,
        participantCount: 60,
        selfJobId: 'GNB',
        selfKills: 4,
        selfDeaths: 1,
        selfAssists: 25,
        selfDamageToPlayers: 1400000,
        selfDamageToObjects: null,
        selfDamageTaken: 800000,
        selfHealing: 600000,
        warningCount: 1,
        uploadStatus: null,
        tags: ['練習'],
      },
    ]),
    getMatchDetail: vi.fn(async () => ({
      matchRecord: {
        match_id: 'm-warn-1',
        recorded_at: '2026-12-24T12:00:00Z',
        duration_sec: 868,
        patch_version: '7.4',
        rule_id: 'secure' as const,
        map_id: 'borderland_ruins',
        collection_mode: 'full' as const,
        validation_status: 'warning' as const,
        own_gc: 'maelstrom' as const,
        own_rank: 2,
        is_draw: false,
        teams: [
          {
            gc: 'maelstrom' as const,
            rank: 2,
            score: 1999,
            score_max: 2400,
            breakdown: null,
          },
        ],
        participants: [
          {
            participant_idx: 0,
            is_self: true,
            gc: 'maelstrom' as const,
            alliance: 'A',
            job_id: 'GNB',
            kills: 4,
            deaths: 1,
            assists: 25,
            damage_to_players: 1400000,
            damage_to_objects: null,
            damage_taken: 800000,
            healing: 600000,
            occupations: 3,
            hold_time_sec: null,
          },
        ],
        warnings: [
          {
            code: 'SCROLL_GAP_DETECTED',
            detail: '高速スクロールにより行飛びを検知しました',
          },
        ],
        self_character_name: 'My Secret Hero',
        self_home_world: 'Belias',
        fingerprint: null,
      },
      memo: '個人用秘密メモ',
      tags: ['練習'],
      uploadStatus: null,
    })),
    getPersonalSummary: vi.fn(async () => ({
      totalMatches: 10,
      fullMatches: 8,
      liteMatches: 2,
      warningMatches: 1,
      winRate: 0.4,
      avgKills: 4.5,
      avgDeaths: 1.5,
      avgAssists: 24.0,
      avgDamageToPlayers: 1200000,
      avgDamageToObjects: null,
      avgDamageTaken: 650000,
      avgHealing: 580000,
    })),
    updateMatchTagsMemo: vi.fn(async () => {}),
    fetchPublicPatches: vi.fn(async () => ({
      currentPatch: '7.4',
      patches: [{ patch: '7.4', label: 'Patch 7.4', releasedAt: '2025-12-16' }],
    })),
    fetchPublicSummary: vi.fn(async () => ({
      patch: '7.4',
      ruleId: 'all',
      sampleMatches: 1240,
      updatedAt: '2026-12-24T00:00:00Z',
      overall: {
        winRate: 0.333,
        avgKills: 3.4,
        avgDeaths: 2.1,
        avgAssists: 21.8,
        avgDamageToPlayers: 985000,
        avgDamageToObjects: null,
        avgDamageTaken: 612000,
        avgHealing: 540000,
      },
      byJob: [
        {
          jobId: 'GNB',
          sampleRows: 4200,
          winRate: 0.341,
          avgKills: 4.1,
          avgDeaths: 1.8,
          avgAssists: 24.5,
          avgDamageToPlayers: 1120000,
          avgDamageToObjects: null,
          avgDamageTaken: 780000,
          avgHealing: 690000,
        },
      ],
    })),
    getSettings: vi.fn(async () => settings),
    updateSettings: vi.fn(async (next) => {
      settings = next;
      return settings;
    }),
    getAuthStatus: vi.fn(async () => auth),
    authRequestChallenge: vi.fn(async (lid) => ({
      challengeId: 'chg_1',
      lodestoneId: lid,
      oneTimeCode: 'AE-STATS-12345678',
      expiresAt: '2026-12-24T23:59:59Z',
    })),
    authVerifyChallenge: vi.fn(async (_challengeId: string, lodestoneId: string) => {
      auth = {
        authenticated: true,
        lodestoneId,
        regionVerified: 'JP',
        verifiedAt: '2026-12-24T12:00:00Z',
      };
      return auth;
    }),
    authRevoke: vi.fn(async () => {
      auth = {
        authenticated: false,
        lodestoneId: null,
        regionVerified: null,
        verifiedAt: null,
      };
      return auth;
    }),
    flushOutbox: vi.fn(async () => ({
      sent: 1,
      deduplicated: 0,
      heldUpgrade: 0,
      retriedLater: 0,
      failedPermanent: 0,
      unauthorized: false,
    })),
    getMatchScreenshots: vi.fn(async () => [
      '20261226_210000_secure_m-warn-1_result.png',
      '20261226_210000_secure_m-warn-1_breakdown.png',
    ]),
    listScreenshotMap: vi.fn(async () => ({
      'm-warn-1': [
        '20261226_210000_secure_m-warn-1_result.png',
        '20261226_210000_secure_m-warn-1_breakdown.png',
      ],
    })),
    openMatchScreenshot: vi.fn(async () => {}),
    openScreenshotsFolder: vi.fn(async () => {}),
    exportDebugBundle: vi.fn(async () => 'debug_captures/test.zip'),
  };
}

describe('AllaganEye Stats UI', () => {
  it('supports upload-free overall stats comparison while unauthenticated and upload OFF', async () => {
    render(<App backend={makeMockBackend(false)} />);
    expect(screen.queryByTestId('debug-badge')).not.toBeInTheDocument();

    fireEvent.click(screen.getByText('統計・全体比較'));
    await waitFor(() => {
      expect(screen.getByTestId('compare-view')).toBeInTheDocument();
      expect(screen.getByText(/1240 試合/)).toBeInTheDocument();
      expect(screen.getByText('985,000')).toBeInTheDocument();
    });
  });

  it('displays warning-flagged local record and never displays self name, home world, or Lodestone ID on screen', async () => {
    render(<App backend={makeMockBackend(false)} />);

    await waitFor(() => {
      expect(screen.getByText('警告あり・未送信')).toBeInTheDocument();
      // Match timestamp is displayed on Dashboard recent matches
      expect(screen.getByText(/\d{4}\/\d{2}\/\d{2} \d{2}:\d{2}/)).toBeInTheDocument();
    });

    // Match timestamp is also displayed on Match List tab
    fireEvent.click(screen.getByText('戦績一覧'));
    await waitFor(() => {
      expect(screen.getByText(/\d{4}\/\d{2}\/\d{2} \d{2}:\d{2}/)).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('警告あり・未送信'));
    await waitFor(() => {
      expect(screen.getByTestId('warning-banner')).toBeInTheDocument();
    });
    expect(screen.queryByText(/My Secret Hero/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Belias/)).not.toBeInTheDocument();
  });

  it('completes Lodestone auth wizard without exposing Lodestone ID on screen and shows debug export only on debug builds', async () => {
    const mock = makeMockBackend(true);
    render(<App backend={mock} />);
    await waitFor(() => {
      expect(screen.getByTestId('debug-badge')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('設定・統計サイト連携'));
    await waitFor(() => {
      expect(screen.getByTestId('debug-export-section')).toBeInTheDocument();
    });

    fireEvent.change(screen.getByLabelText('Lodestone ID'), { target: { value: '12345678' } });
    fireEvent.click(screen.getByText('ワンタイムコード発行'));
    await waitFor(() => {
      expect(screen.getByText('AE-STATS-12345678')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByText('認証を検証する'));
    await waitFor(() => {
      expect(screen.getByTestId('auth-connected-box')).toBeInTheDocument();
    });
    expect(mock.authVerifyChallenge).toHaveBeenCalledWith('chg_1', '12345678');
    expect(screen.queryByText(/12345678/)).not.toBeInTheDocument();
  });

  it('shows DXGI black-screen advisory banner and switches to WGC with one click', async () => {
    const mock = makeMockBackend(false);
    mock.getMonitorStatus = vi.fn(async () => ({
      running: true,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
      advisory: {
        code: 'DXGI_BLACK_SCREEN',
        message:
          'DXGI でゲーム画面を読み取れていません（お使いの画面表示自体は正常ですが、ツール側で映像を取得できていない状態です）。FF14 を仮想フルスクリーン／ウィンドウモードにしたうえで、「Windows.Graphics.Capture (WGC)」へ切り替えてお試しください。',
        suggestSwitchToWgc: true,
      },
    }));
    mock.startMonitoring = vi.fn(async () => ({
      running: true,
      state: 'idle' as const,
      captureMode: 'wgc',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
      advisory: null,
    }));

    render(<App backend={mock} />);
    await waitFor(() => {
      expect(screen.getByTestId('capture-advisory-banner')).toBeInTheDocument();
      expect(screen.getByTestId('switch-wgc-button')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByTestId('switch-wgc-button'));
    await waitFor(() => {
      expect(mock.updateSettings).toHaveBeenCalledWith(
        expect.objectContaining({ captureMode: 'wgc' }),
      );
      expect(mock.startMonitoring).toHaveBeenCalled();
    });
  });

  it('shows pending outbox banner and flushes outbox on button click', async () => {
    const mock = makeMockBackend(false);
    mock.getMonitorStatus = vi.fn(async () => ({
      running: false,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 2,
      heldUpgradeCount: 0,
    }));

    render(<App backend={mock} />);
    await waitFor(() => {
      expect(screen.getByTestId('pending-outbox-banner')).toBeInTheDocument();
      expect(screen.getByTestId('flush-outbox-button')).toBeInTheDocument();
    });

    fireEvent.click(screen.getByTestId('flush-outbox-button'));
    await waitFor(() => {
      expect(mock.flushOutbox).toHaveBeenCalled();
    });
  });

  it('shows exclusive fullscreen warning banner without WGC switch button', async () => {
    const mock = makeMockBackend(false);
    mock.getMonitorStatus = vi.fn(async () => ({
      running: true,
      state: 'idle' as const,
      captureMode: 'dxgi_dda',
      pendingOutboxCount: 0,
      heldUpgradeCount: 0,
      advisory: {
        code: 'EXCLUSIVE_FULLSCREEN',
        message:
          'FF14 がフルスクリーンモードで動作しています。仮想フルスクリーンモードまたはウィンドウモードへ変更してください。',
        suggestSwitchToWgc: false,
      },
    }));

    render(<App backend={mock} />);
    await waitFor(() => {
      expect(screen.getByTestId('capture-advisory-banner')).toBeInTheDocument();
      expect(
        screen.getByText('FF14 がフルスクリーンモードで動作しています（非対応）'),
      ).toBeInTheDocument();
    });
    expect(screen.queryByTestId('switch-wgc-button')).not.toBeInTheDocument();
  });

  it('supports match list multi-filters (job/mode/tag) and compare job diff & small-cell fallback', async () => {
    render(<App backend={makeMockBackend(false)} />);

    // Match list filters
    fireEvent.click(screen.getByText('戦績一覧'));
    await waitFor(() => {
      expect(screen.getByLabelText('タグ検索')).toBeInTheDocument();
    });
    fireEvent.change(screen.getByLabelText('タグ検索'), { target: { value: '練習' } });
    expect(screen.getByText('警告あり・未送信')).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('ジョブフィルタ'), { target: { value: 'MNK' } });
    expect(screen.queryByText('警告あり・未送信')).not.toBeInTheDocument();

    // Compare view: diff + job comparison + suppressed job fallback + personal by-job table
    fireEvent.click(screen.getByText('統計・全体比較'));
    await waitFor(() => {
      expect(screen.getByTestId('personal-by-job-card')).toBeInTheDocument();
      expect(screen.getByText('+6.7%pt')).toBeInTheDocument();
    });
    fireEvent.change(screen.getByLabelText('比較ジョブ'), { target: { value: 'GNB' } });
    await waitFor(() => {
      expect(screen.getByText(/サンプル 4200 件/)).toBeInTheDocument();
    });
    fireEvent.change(screen.getByLabelText('比較ジョブ'), { target: { value: 'PCT' } });
    await waitFor(() => {
      expect(screen.getByTestId('compare-insufficient-data')).toBeInTheDocument();
    });
  });

  it('toggles optional result screenshot saving (default OFF) and opens screenshots folder from settings', async () => {
    const mock = makeMockBackend(false);
    render(<App backend={mock} />);

    fireEvent.click(screen.getByText('設定・統計サイト連携'));
    await waitFor(() => {
      expect(screen.getByTestId('screenshot-settings-card')).toBeInTheDocument();
    });

    const checkbox = screen.getByLabelText('リザルト画面を画像（PNG）で自動保存する（既定 OFF）');
    expect(checkbox).not.toBeChecked();

    fireEvent.click(checkbox);
    await waitFor(() => {
      expect(mock.updateSettings).toHaveBeenCalledWith(
        expect.objectContaining({ saveResultScreenshots: true }),
      );
      expect(checkbox).toBeChecked();
    });

    fireEvent.click(screen.getByTestId('open-screenshots-folder-button'));
    await waitFor(() => {
      expect(mock.openScreenshotsFolder).toHaveBeenCalledWith(undefined);
    });
  });

  it('opens saved screenshots directly from dashboard and match list without navigating and from match detail', async () => {
    const mock = makeMockBackend(false);
    render(<App backend={mock} />);

    // Open directly from Dashboard recent matches without triggering row click navigation
    await waitFor(() => {
      expect(screen.getByTestId('open-dash-result-m-warn-1')).toBeInTheDocument();
    });
    fireEvent.click(screen.getByTestId('open-dash-result-m-warn-1'));
    await waitFor(() => {
      expect(mock.openMatchScreenshot).toHaveBeenCalledWith(
        'm-warn-1',
        '20261226_210000_secure_m-warn-1_result.png',
      );
    });
    expect(screen.queryByTestId('match-detail-view')).not.toBeInTheDocument();

    // Open directly from Match List without triggering row click navigation
    fireEvent.click(screen.getByText('戦績一覧'));
    await waitFor(() => {
      expect(screen.getByTestId('open-list-result-m-warn-1')).toBeInTheDocument();
      expect(screen.getByTestId('open-list-breakdown-m-warn-1')).toBeInTheDocument();
    });
    fireEvent.click(screen.getByTestId('open-list-result-m-warn-1'));
    fireEvent.click(screen.getByTestId('open-list-breakdown-m-warn-1'));
    await waitFor(() => {
      expect(mock.openMatchScreenshot).toHaveBeenCalledWith(
        'm-warn-1',
        '20261226_210000_secure_m-warn-1_result.png',
      );
      expect(mock.openMatchScreenshot).toHaveBeenCalledWith(
        'm-warn-1',
        '20261226_210000_secure_m-warn-1_breakdown.png',
      );
    });
    expect(screen.queryByTestId('match-detail-view')).not.toBeInTheDocument();

    // Open from Match Detail buttons and folder button (still no embedded <img>)
    fireEvent.click(screen.getByText('警告あり・未送信'));
    await waitFor(() => {
      expect(screen.getByTestId('match-screenshots-section')).toBeInTheDocument();
      expect(screen.getByTestId('open-detail-result-button')).toBeInTheDocument();
      expect(screen.getByTestId('open-detail-breakdown-button')).toBeInTheDocument();
    });
    expect(screen.queryByRole('img')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('open-detail-result-button'));
    fireEvent.click(screen.getByTestId('open-detail-breakdown-button'));
    fireEvent.click(screen.getByTestId('open-match-screenshots-button'));
    await waitFor(() => {
      expect(mock.openMatchScreenshot).toHaveBeenCalledTimes(5);
      expect(mock.openScreenshotsFolder).toHaveBeenCalledWith('m-warn-1');
    });
  });
});
