import { invoke } from '@tauri-apps/api/core';
import type {
  AppSettings,
  AuthChallengeResponse,
  AuthStatusDto,
  BuildInfo,
  FlushReport,
  MatchDetail,
  MatchListItem,
  MonitorStatusDto,
  PersonalSummary,
  PublicPatchesResponse,
  PublicSummaryResponse,
} from './types';

export interface BackendApi {
  getBuildInfo(): Promise<BuildInfo>;
  getMonitorStatus(): Promise<MonitorStatusDto>;
  startMonitoring(): Promise<MonitorStatusDto>;
  stopMonitoring(): Promise<MonitorStatusDto>;
  listMatches(filter?: Record<string, string | number | undefined>): Promise<MatchListItem[]>;
  getMatchDetail(matchId: string): Promise<MatchDetail | null>;
  getPersonalSummary(
    patchVersion?: string,
    ruleId?: string,
    jobId?: string,
  ): Promise<PersonalSummary>;
  updateMatchTagsMemo(matchId: string, memo: string, tags: string[]): Promise<void>;
  fetchPublicPatches(): Promise<PublicPatchesResponse>;
  fetchPublicSummary(patch: string, ruleId: string): Promise<PublicSummaryResponse>;
  getSettings(): Promise<AppSettings>;
  updateSettings(settings: AppSettings): Promise<AppSettings>;
  getAuthStatus(): Promise<AuthStatusDto>;
  authRequestChallenge(lodestoneId: string): Promise<AuthChallengeResponse>;
  authVerifyChallenge(challengeId: string, lodestoneId: string): Promise<AuthStatusDto>;
  authRevoke(): Promise<AuthStatusDto>;
  flushOutbox?(): Promise<FlushReport>;
  getMatchScreenshots?(matchId: string): Promise<string[]>;
  listScreenshotMap?(): Promise<Record<string, string[]>>;
  openMatchScreenshot?(matchId: string, fileName?: string): Promise<void>;
  openScreenshotsFolder?(matchId?: string): Promise<void>;
  listDebugCaptures?(): Promise<string[]>;
  exportDebugBundle?(folderName: string): Promise<string>;
}

export const tauriBackend: BackendApi = {
  getBuildInfo: () => invoke('get_build_info'),
  getMonitorStatus: () => invoke('get_monitor_status'),
  startMonitoring: () => invoke('start_monitoring'),
  stopMonitoring: () => invoke('stop_monitoring'),
  listMatches: (filter) => invoke('list_matches', { filter }),
  getMatchDetail: (matchId) => invoke('get_match_detail', { matchId }),
  getPersonalSummary: (patchVersion, ruleId, jobId) =>
    invoke('get_personal_summary', { patchVersion, ruleId, jobId }),
  updateMatchTagsMemo: (matchId, memo, tags) =>
    invoke('update_match_tags_memo', { matchId, memo, tags }),
  fetchPublicPatches: () => invoke('fetch_public_patches'),
  fetchPublicSummary: (patch, ruleId) => invoke('fetch_public_summary', { patch, ruleId }),
  getSettings: () => invoke('get_settings'),
  updateSettings: (settings) => invoke('update_settings', { settings }),
  getAuthStatus: () => invoke('get_auth_status'),
  authRequestChallenge: (lodestoneId) => invoke('auth_request_challenge', { lodestoneId }),
  authVerifyChallenge: (challengeId, lodestoneId) =>
    invoke('auth_verify_challenge', { challengeId, lodestoneId }),
  authRevoke: () => invoke('auth_revoke'),
  flushOutbox: () => invoke('flush_outbox'),
  getMatchScreenshots: (matchId) => invoke('get_match_screenshots', { matchId }),
  listScreenshotMap: () => invoke('list_screenshot_map'),
  openMatchScreenshot: (matchId, fileName) =>
    invoke('open_match_screenshot', { matchId, fileName: fileName ?? null }),
  openScreenshotsFolder: (matchId) =>
    invoke('open_screenshots_folder', { matchId: matchId ?? null }),
  listDebugCaptures: () => invoke('list_debug_captures'),
  exportDebugBundle: (folderName) => invoke('export_debug_bundle', { folderName }),
};
