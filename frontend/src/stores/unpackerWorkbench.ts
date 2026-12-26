import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import {
  unpackAnalyzePaths,
  unpackCancel,
  unpackIsRunning,
  unpackStart,
  type BatchExtractResult,
  type SingleExtractResult,
  type UnpackAnalysisReport,
  type UnpackConflictPolicy,
  type UnpackExtractRequest,
  type UnpackFolderNamingMode,
  type UnpackProgressEvent,
} from "../api/tauri";

export interface UnpackResultCard extends SingleExtractResult {
  cardId?: string;
}

export interface UnpackBatchState extends Omit<BatchExtractResult, "results"> {
  results: UnpackResultCard[];
}

export interface UnpackRunOptions {
  outRoot: string | null;
  subfolder: boolean;
  recursive: boolean;
  maxDepth: number;
  naming: UnpackFolderNamingMode;
  conflict: UnpackConflictPolicy;
  allowPackageUnpack: boolean;
}

type ResumeMergeState =
  | {
      mode: "resume-card";
      cardId?: string;
      srcPath: string;
      pendingPathKeys: string[];
      fileName: string;
      outputDir: string;
    }
  | {
      mode: "retry-depth1";
      targets: Array<{
        cardId?: string;
        srcKey: string;
        sourceKeys: string[];
      }>;
    };

export function normalizePathKey(p: string): string {
  let s = p.trim();
  if (s.startsWith("\\\\?\\") || s.startsWith("//?/")) {
    s = s.slice(4);
  }
  s = s.replace(/\\/g, "/");
  while (s.length > 1 && s.endsWith("/")) {
    if (s.length === 3 && /^[a-zA-Z]:\/$/.test(s)) break;
    s = s.slice(0, -1);
  }
  return s.toLowerCase();
}

export function cardKey(r: Pick<UnpackResultCard, "cardId" | "srcPath">): string {
  return r.cardId || r.srcPath;
}

const queuePaths = ref<string[]>([]);
const analyses = ref<UnpackAnalysisReport[]>([]);
const analyzing = ref(false);
const running = ref(false);
const progress = ref<UnpackProgressEvent | null>(null);
const lastBatch = ref<UnpackBatchState | null>(null);
const manualPassword = ref("");
const resumePasswords = ref<Record<string, string>>({});
const expandedPreviews = ref<Record<string, boolean>>({});
const expandedLogs = ref<Record<string, boolean>>({});
const addedExePaths = ref<Record<string, boolean>>({});
const errorMsg = ref("");
const noticeMsg = ref("");
const inFlightKeys = ref<Set<string>>(new Set());

let activeResumeMerge: ResumeMergeState | null = null;
let analyzeSeq = 0;
let cardSeq = 0;
let backendStateSeq = 0;
let startDispatching = false;
let stateGeneration = 0;
let unlistenProgress: (() => void) | null = null;
let unlistenFinished: (() => void) | null = null;
let listenerInitPromise: Promise<void> | null = null;
const suppressedWhileAnalyzing = new Set<string>();

function nextCardId(): string {
  return `card-${++cardSeq}`;
}

function collectCardKeys(card: Pick<UnpackResultCard, "srcPath" | "sourcePaths">, target: Set<string>) {
  if (card.srcPath) {
    target.add(normalizePathKey(card.srcPath));
  }
  if (Array.isArray(card.sourcePaths)) {
    for (const sp of card.sourcePaths) {
      if (sp) target.add(normalizePathKey(sp));
    }
  }
}

function isAutoRemovable(res: Pick<SingleExtractResult, "ok" | "innerPaused" | "cancelled">): boolean {
  return (res.ok && !res.cancelled) || (res.innerPaused && !res.cancelled);
}

function isPathInFlight(path: string): boolean {
  return inFlightKeys.value.has(normalizePathKey(path));
}

const hasNeedsPassword = computed(() =>
  Boolean(lastBatch.value?.results.some((r) => r.needsPassword))
);

const canClearResults = computed(() => !(running.value && activeResumeMerge !== null));

export async function ensureUnpackBackendListeners(): Promise<void> {
  const gen = stateGeneration;
  if (!listenerInitPromise) {
    listenerInitPromise = (async () => {
      if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
        const progUnlisten = await listen<UnpackProgressEvent>("unpack:progress", (event) => {
          progress.value = event.payload;
        });
        if (gen !== stateGeneration) {
          progUnlisten();
          return;
        }
        unlistenProgress = progUnlisten;

        const finUnlisten = await listen<BatchExtractResult>("unpack:finished", (event) => {
          handleUnpackFinished(event.payload);
        });
        if (gen !== stateGeneration) {
          finUnlisten();
          return;
        }
        unlistenFinished = finUnlisten;
      }
    })().catch((err) => {
      if (gen === stateGeneration) {
        unlistenProgress?.();
        unlistenProgress = null;
        unlistenFinished?.();
        unlistenFinished = null;
        listenerInitPromise = null;
      }
      throw err;
    });
  }
  await listenerInitPromise;
  if (gen !== stateGeneration) return;
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;

  // Subscribe BEFORE querying unpackIsRunning() so a finish event cannot slip into a TOCTOU gap.
  // Also snapshot backendStateSeq so a stale `true` response cannot overwrite a newer finish event.
  const stateSeqBefore = backendStateSeq;
  let backendRunning: boolean;
  try {
    backendRunning = await unpackIsRunning();
  } catch {
    return;
  }
  if (gen !== stateGeneration) return;
  if (startDispatching || stateSeqBefore !== backendStateSeq) return;
  if (!backendRunning && running.value) {
    running.value = false;
    progress.value = null;
    activeResumeMerge = null;
    inFlightKeys.value = new Set();
  } else if (backendRunning && !running.value) {
    running.value = true;
  }
}

export async function analyzeQueue(
  paths: string[],
  rollbackOnErrorPaths?: string[],
  emptyNoticeMessage?: string
): Promise<void> {
  if (paths.length === 0) {
    analyzeSeq++;
    analyses.value = [];
    queuePaths.value = [];
    analyzing.value = false;
    suppressedWhileAnalyzing.clear();
    return;
  }
  const seq = ++analyzeSeq;
  const prevKeys = new Set(analyses.value.map((a) => normalizePathKey(a.path)));
  const isAddingNew = Boolean(rollbackOnErrorPaths && rollbackOnErrorPaths.length > 0);
  analyzing.value = true;
  errorMsg.value = "";
  if (isAddingNew) {
    noticeMsg.value = "";
  }
  try {
    const rawRes = await unpackAnalyzePaths([...paths]);
    if (seq !== analyzeSeq) return;
    const filtered =
      suppressedWhileAnalyzing.size > 0
        ? rawRes.filter((a) => !suppressedWhileAnalyzing.has(normalizePathKey(a.path)))
        : rawRes;
    analyses.value = filtered;
    queuePaths.value = filtered.map((a) => a.path);

    if (isAddingNew && emptyNoticeMessage) {
      const hasNew = filtered.some((a) => !prevKeys.has(normalizePathKey(a.path)));
      if (!hasNew) {
        noticeMsg.value = emptyNoticeMessage;
      }
    }
  } catch (err) {
    if (seq !== analyzeSeq) return;
    if (rollbackOnErrorPaths && rollbackOnErrorPaths.length > 0) {
      // Keep queuePaths strictly aligned with committed analyses so superseded additions cannot leave zombies.
      queuePaths.value = analyses.value.map((a) => a.path);
    }
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    if (seq === analyzeSeq) {
      analyzing.value = false;
      suppressedWhileAnalyzing.clear();
    }
  }
}

export async function addPaths(incoming: string[], emptyNoticeMessage?: string): Promise<void> {
  if (incoming.length === 0) return;
  const seen = new Set(queuePaths.value.map(normalizePathKey));
  const newlyAdded: string[] = [];
  for (const p of incoming) {
    const trimmed = p.trim();
    if (!trimmed) continue;
    const key = normalizePathKey(trimmed);
    if (!seen.has(key)) {
      seen.add(key);
      queuePaths.value.push(trimmed);
      newlyAdded.push(trimmed);
      suppressedWhileAnalyzing.delete(key);
    }
  }
  if (newlyAdded.length === 0) return;
  await analyzeQueue(queuePaths.value, newlyAdded, emptyNoticeMessage);
}

export function removeFromQueue(path: string): void {
  if (isPathInFlight(path)) return;
  const targetKey = normalizePathKey(path);
  analyses.value = analyses.value.filter((a) => normalizePathKey(a.path) !== targetKey);
  queuePaths.value = queuePaths.value.filter((p) => normalizePathKey(p) !== targetKey);
  for (const k of Object.keys(expandedPreviews.value)) {
    if (normalizePathKey(k) === targetKey) {
      delete expandedPreviews.value[k];
    }
  }
  if (analyzing.value) {
    suppressedWhileAnalyzing.add(targetKey);
  }
}

export function clearQueue(): void {
  const retainedAnalyses: UnpackAnalysisReport[] = [];
  for (const item of analyses.value) {
    if (isPathInFlight(item.path)) {
      retainedAnalyses.push(item);
    } else {
      const key = normalizePathKey(item.path);
      for (const k of Object.keys(expandedPreviews.value)) {
        if (normalizePathKey(k) === key) {
          delete expandedPreviews.value[k];
        }
      }
    }
  }
  analyses.value = retainedAnalyses;
  queuePaths.value = queuePaths.value.filter((p) => isPathInFlight(p));
  if (analyzing.value) {
    // Cancel any in-flight folder/file analysis so expanded child archives cannot resurrect.
    analyzeSeq++;
    analyzing.value = false;
    suppressedWhileAnalyzing.clear();
  }
  errorMsg.value = "";
  noticeMsg.value = "";
}

export function clearResults(): void {
  if (!canClearResults.value) return;
  lastBatch.value = null;
  resumePasswords.value = {};
  expandedLogs.value = {};
  addedExePaths.value = {};
}

export async function startExtract(
  opts: UnpackRunOptions,
  overridePaths?: string[],
  preserveMerge = false,
  beforeStart?: () => Promise<void> | void,
  passwordOverride?: string
): Promise<void> {
  const targets = overridePaths ?? analyses.value.map((a) => a.path);
  if (targets.length === 0 || running.value || analyzing.value) return;
  errorMsg.value = "";
  noticeMsg.value = "";
  progress.value = null;
  if (!preserveMerge) {
    activeResumeMerge = null;
    inFlightKeys.value = new Set(targets.map(normalizePathKey));
  } else if (activeResumeMerge?.mode === "retry-depth1") {
    inFlightKeys.value = new Set(targets.map(normalizePathKey));
  }
  backendStateSeq++;
  running.value = true;
  startDispatching = true;
  try {
    await beforeStart?.();
    const req: UnpackExtractRequest = {
      paths: targets,
      outRoot: opts.outRoot,
      subfolder: opts.subfolder,
      manualPassword: passwordOverride ?? manualPassword.value,
      recursive: opts.recursive,
      maxDepth: Math.max(1, Math.min(10, Number(opts.maxDepth) || 5)),
      naming: opts.naming,
      conflict: opts.conflict,
      allowPackageUnpack: opts.allowPackageUnpack,
    };
    await unpackStart(req);
  } catch (err) {
    activeResumeMerge = null;
    inFlightKeys.value = new Set();
    running.value = false;
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    startDispatching = false;
  }
}

export async function resumeResultWithPassword(
  r: UnpackResultCard,
  opts: UnpackRunOptions,
  pwOverride?: string,
  beforeStart?: () => Promise<void> | void
): Promise<void> {
  if (running.value) return;
  const key = cardKey(r);
  const typed = resumePasswords.value[key];
  const pw = (pwOverride ?? (typed && typed.trim() ? typed : manualPassword.value)).trim();
  if (!pw) return;
  errorMsg.value = "";
  noticeMsg.value = "";
  progress.value = null;
  activeResumeMerge = {
    mode: "resume-card",
    cardId: r.cardId,
    srcPath: r.srcPath,
    pendingPathKeys: r.pendingPasswordPaths.map(normalizePathKey),
    fileName: r.fileName,
    outputDir: r.outputDir,
  };
  backendStateSeq++;
  running.value = true;
  startDispatching = true;
  try {
    await beforeStart?.();
    if (r.innerPaused && r.pendingPasswordPaths.length > 0) {
      inFlightKeys.value = new Set();
      await unpackStart({
        paths: r.pendingPasswordPaths,
        outRoot: r.outputDir,
        subfolder: false,
        manualPassword: pw,
        recursive: opts.recursive,
        maxDepth: Math.max(1, Math.min(10, Number(opts.maxDepth) || 5)),
        naming: opts.naming,
        conflict: opts.conflict,
        allowPackageUnpack: opts.allowPackageUnpack,
        reuseExactOutDir: true,
        deleteSourceOnSuccess: true,
        resumeToken: r.resumeToken,
      });
    } else {
      const retryPaths = r.sourcePaths?.length ? r.sourcePaths : [r.srcPath];
      inFlightKeys.value = new Set(retryPaths.map(normalizePathKey));
      await unpackStart({
        paths: retryPaths,
        outRoot: opts.outRoot,
        subfolder: opts.subfolder,
        manualPassword: pw,
        recursive: opts.recursive,
        maxDepth: Math.max(1, Math.min(10, Number(opts.maxDepth) || 5)),
        naming: opts.naming,
        conflict: opts.conflict,
        allowPackageUnpack: opts.allowPackageUnpack,
      });
    }
  } catch (err) {
    activeResumeMerge = null;
    inFlightKeys.value = new Set();
    running.value = false;
    errorMsg.value = err instanceof Error ? err.message : String(err);
  } finally {
    startDispatching = false;
  }
}

export async function retryFailedWithPassword(
  opts: UnpackRunOptions,
  beforeStart?: () => Promise<void> | void
): Promise<void> {
  if (!lastBatch.value || running.value) return;
  const trimmedPw = manualPassword.value.trim();
  if (!trimmedPw) return;
  const pausedCards = lastBatch.value.results.filter(
    (r) => r.needsPassword && r.innerPaused && r.pendingPasswordPaths.length > 0
  );
  const depth1Failures = lastBatch.value.results.filter(
    (r) => r.needsPassword && !r.innerPaused
  );
  if (pausedCards.length > 0) {
    await resumeResultWithPassword(pausedCards[0], opts, trimmedPw, beforeStart);
    return;
  }
  if (depth1Failures.length > 0) {
    const seen = new Set<string>();
    const retryPaths: string[] = [];
    for (const r of depth1Failures) {
      const list = r.sourcePaths?.length ? r.sourcePaths : [r.srcPath];
      for (const p of list) {
        const k = normalizePathKey(p);
        if (!seen.has(k)) {
          seen.add(k);
          retryPaths.push(p);
        }
      }
    }
    activeResumeMerge = {
      mode: "retry-depth1",
      targets: depth1Failures.map((r) => ({
        cardId: r.cardId,
        srcKey: normalizePathKey(r.srcPath),
        sourceKeys: (r.sourcePaths?.length ? r.sourcePaths : [r.srcPath]).map(normalizePathKey),
      })),
    };
    await startExtract(opts, retryPaths, true, beforeStart, trimmedPw);
  }
}

export function handleUnpackFinished(payload: BatchExtractResult): void {
  backendStateSeq++;
  const incomingWithIds: UnpackResultCard[] = (payload.results ?? []).map((r) => ({
    ...r,
    cardId: nextCardId(),
  }));
  const merge = activeResumeMerge;
  activeResumeMerge = null;
  const completedQueueKeys = new Set<string>();

  if (merge && lastBatch.value) {
    const nextResults: UnpackResultCard[] = lastBatch.value.results.map((item) => ({ ...item }));
    if (merge.mode === "resume-card") {
      let idx = merge.cardId
        ? nextResults.findIndex((item) => item.cardId === merge.cardId)
        : -1;
      if (idx < 0) {
        const mergeKey = normalizePathKey(merge.srcPath);
        idx = nextResults.findIndex((item) => normalizePathKey(item.srcPath) === mergeKey);
      }
      if (idx >= 0) {
        const prev = nextResults[idx];
        if (incomingWithIds.length === 0) {
          nextResults[idx] = {
            ...prev,
            cancelled: payload.cancelled,
          };
        } else {
          const resolvedKeys = new Set<string>();
          for (const res of incomingWithIds) {
            const srcKey = normalizePathKey(res.srcPath);
            if (res.ok && !res.innerPaused && !res.cancelled) {
              resolvedKeys.add(srcKey);
            } else if (
              res.needsPassword &&
              res.innerPaused &&
              !res.cancelled &&
              res.pendingPasswordPaths.length > 0 &&
              !res.pendingPasswordPaths.some((p) => normalizePathKey(p) === srcKey)
            ) {
              // This pending archive finished extracting and re-paused on deeper child archive(s).
              resolvedKeys.add(srcKey);
            }
          }
          const pendingSeen = new Set<string>();
          const stillPending: string[] = [];
          const pushPending = (p: string) => {
            const key = normalizePathKey(p);
            if (!pendingSeen.has(key)) {
              pendingSeen.add(key);
              stillPending.push(p);
            }
          };
          if (prev.innerPaused) {
            for (const p of prev.pendingPasswordPaths) {
              if (!resolvedKeys.has(normalizePathKey(p))) {
                pushPending(p);
              }
            }
            for (const res of incomingWithIds) {
              if (res.needsPassword && res.innerPaused) {
                for (const p of res.pendingPasswordPaths) {
                  pushPending(p);
                }
              }
            }
          } else {
            for (const res of incomingWithIds) {
              if (res.needsPassword) {
                for (const p of res.pendingPasswordPaths) {
                  pushPending(p);
                }
              }
            }
          }
          const incomingGames = incomingWithIds.flatMap((x) => x.detectedGames ?? []);
          const seenGames = new Set<string>();
          const mergedGames = [...(prev.detectedGames ?? []), ...incomingGames].filter((g) => {
            const gk = g.exePath.toLowerCase();
            if (seenGames.has(gk)) return false;
            seenGames.add(gk);
            return true;
          });
          const anyCancelled = incomingWithIds.some((x) => x.cancelled);
          const anyNeedsPw = prev.innerPaused
            ? stillPending.length > 0 || incomingWithIds.some((x) => x.needsPassword)
            : incomingWithIds.some((x) => x.needsPassword) ||
              (incomingWithIds.some((x) => x.innerPaused) && stillPending.length > 0);
          const allOk =
            incomingWithIds.every((x) => x.ok) && stillPending.length === 0 && !anyCancelled;
          const nextInnerPaused =
            stillPending.length > 0 &&
            (prev.innerPaused || incomingWithIds.some((x) => x.innerPaused));
          const nextResumeToken =
            incomingWithIds.find((x) => x.resumeToken)?.resumeToken ??
            (nextInnerPaused ? prev.resumeToken : undefined);
          const nextOutputDir = prev.innerPaused
            ? merge.outputDir || prev.outputDir
            : incomingWithIds[0].outputDir || merge.outputDir || prev.outputDir;

          const updated: UnpackResultCard = {
            ...prev,
            cardId: prev.cardId,
            srcPath: merge.srcPath,
            sourcePaths: prev.innerPaused
              ? prev.sourcePaths?.length
                ? prev.sourcePaths
                : incomingWithIds[0]?.sourcePaths
              : incomingWithIds[0]?.sourcePaths?.length
                ? incomingWithIds[0].sourcePaths
                : prev.sourcePaths,
            fileName: merge.fileName,
            outputDir: nextOutputDir,
            ok: allOk,
            cancelled: anyCancelled,
            needsPassword: anyNeedsPw,
            innerPaused: nextInnerPaused,
            pendingPasswordPaths: stillPending,
            resumeToken: nextResumeToken,
            blockedPackage: incomingWithIds.some((x) => x.blockedPackage),
            layers: prev.layers + incomingWithIds.reduce((acc, x) => acc + x.layers, 0),
            files: prev.files + incomingWithIds.reduce((acc, x) => acc + x.files, 0),
            skippedConflicts:
              prev.skippedConflicts + incomingWithIds.reduce((acc, x) => acc + x.skippedConflicts, 0),
            blockedEntries:
              prev.blockedEntries + incomingWithIds.reduce((acc, x) => acc + x.blockedEntries, 0),
            elapsedSec: Number(
              (prev.elapsedSec + incomingWithIds.reduce((acc, x) => acc + x.elapsedSec, 0)).toFixed(2)
            ),
            passwordUsed:
              incomingWithIds.find((x) => x.passwordUsed)?.passwordUsed || prev.passwordUsed,
            engineUsed: incomingWithIds.find((x) => x.engineUsed)?.engineUsed || prev.engineUsed,
            message: incomingWithIds[incomingWithIds.length - 1]?.message || prev.message,
            logs: [...(prev.logs ?? []), ...incomingWithIds.flatMap((x) => x.logs ?? [])],
            detectedGames: mergedGames,
          };
          nextResults[idx] = updated;

          // Only remove from pending queue when a depth-1 failed item (still in queue) resolves.
          // innerPaused cards were already removed when they paused.
          if (!prev.innerPaused && isAutoRemovable(updated)) {
            collectCardKeys(prev, completedQueueKeys);
            for (const res of incomingWithIds) {
              collectCardKeys(res, completedQueueKeys);
            }
          }
        }
      }
    } else if (merge.mode === "retry-depth1") {
      const incomingByKey = new Map<string, UnpackResultCard>();
      for (const res of incomingWithIds) {
        incomingByKey.set(normalizePathKey(res.srcPath), res);
        if (Array.isArray(res.sourcePaths)) {
          for (const sp of res.sourcePaths) {
            incomingByKey.set(normalizePathKey(sp), res);
          }
        }
      }
      for (const target of merge.targets) {
        let idx = target.cardId
          ? nextResults.findIndex((item) => item.cardId === target.cardId)
          : -1;
        if (idx < 0) {
          idx = nextResults.findIndex((item) => normalizePathKey(item.srcPath) === target.srcKey);
        }
        if (idx < 0) continue;
        let replacement = incomingByKey.get(target.srcKey);
        if (!replacement) {
          for (const sk of target.sourceKeys) {
            if (incomingByKey.has(sk)) {
              replacement = incomingByKey.get(sk);
              break;
            }
          }
        }
        if (!replacement) continue;
        const prev = nextResults[idx];
        const updated: UnpackResultCard = {
          ...replacement,
          cardId: prev.cardId,
        };
        nextResults[idx] = updated;
        if (isAutoRemovable(updated)) {
          collectCardKeys(prev, completedQueueKeys);
          collectCardKeys(updated, completedQueueKeys);
        }
      }
    }

    const succeeded = nextResults.filter((r) => r.ok).length;
    const failed = nextResults.length - succeeded;
    const cancelled = Boolean(payload.cancelled || nextResults.some((r) => r.cancelled));
    const warnings = [...(lastBatch.value.warnings ?? []), ...(payload.warnings ?? [])];
    lastBatch.value = {
      taskId: payload.taskId || lastBatch.value.taskId,
      succeeded,
      failed,
      cancelled,
      results: nextResults,
      warnings: warnings.length > 0 ? warnings : undefined,
    };
  } else {
    const prevResults = lastBatch.value?.results ?? [];
    const nextResults = [...incomingWithIds, ...prevResults];
    const succeeded = nextResults.filter((r) => r.ok).length;
    const failed = nextResults.length - succeeded;
    const cancelled = Boolean(payload.cancelled || incomingWithIds.some((r) => r.cancelled));
    const warnings = [...(payload.warnings ?? []), ...(lastBatch.value?.warnings ?? [])];
    lastBatch.value = {
      taskId: payload.taskId || lastBatch.value?.taskId || "",
      succeeded,
      failed,
      cancelled,
      results: nextResults,
      warnings: warnings.length > 0 ? warnings : undefined,
    };
    for (const res of incomingWithIds) {
      if (isAutoRemovable(res)) {
        collectCardKeys(res, completedQueueKeys);
      }
    }
  }

  if (completedQueueKeys.size > 0) {
    analyses.value = analyses.value.filter((a) => {
      if (completedQueueKeys.has(normalizePathKey(a.path))) {
        delete expandedPreviews.value[a.path];
        return false;
      }
      return true;
    });
    queuePaths.value = queuePaths.value.filter(
      (p) => !completedQueueKeys.has(normalizePathKey(p))
    );
    if (analyzing.value) {
      for (const ck of completedQueueKeys) {
        suppressedWhileAnalyzing.add(ck);
      }
    }
  }

  if (payload.warnings && payload.warnings.length > 0) {
    errorMsg.value = payload.warnings.join("；");
  }
  inFlightKeys.value = new Set();
  running.value = false;
  progress.value = null;
}

export async function cancelExtract(): Promise<void> {
  await unpackCancel();
}

export function resetUnpackerWorkbenchState(): void {
  stateGeneration++;
  unlistenProgress?.();
  unlistenProgress = null;
  unlistenFinished?.();
  unlistenFinished = null;
  listenerInitPromise = null;
  activeResumeMerge = null;
  analyzeSeq = 0;
  cardSeq = 0;
  backendStateSeq = 0;
  startDispatching = false;
  suppressedWhileAnalyzing.clear();

  queuePaths.value = [];
  analyses.value = [];
  analyzing.value = false;
  running.value = false;
  progress.value = null;
  lastBatch.value = null;
  manualPassword.value = "";
  resumePasswords.value = {};
  expandedPreviews.value = {};
  expandedLogs.value = {};
  addedExePaths.value = {};
  errorMsg.value = "";
  noticeMsg.value = "";
  inFlightKeys.value = new Set();
}

export function useUnpackerWorkbenchStore() {
  return {
    queuePaths,
    analyses,
    analyzing,
    running,
    progress,
    lastBatch,
    manualPassword,
    resumePasswords,
    expandedPreviews,
    expandedLogs,
    addedExePaths,
    errorMsg,
    noticeMsg,
    inFlightKeys,
    hasNeedsPassword,
    canClearResults,
    normalizePathKey,
    cardKey,
    isPathInFlight,
    ensureUnpackBackendListeners,
    analyzeQueue,
    addPaths,
    removeFromQueue,
    clearQueue,
    clearResults,
    startExtract,
    resumeResultWithPassword,
    retryFailedWithPassword,
    handleUnpackFinished,
    cancelExtract,
  };
}
