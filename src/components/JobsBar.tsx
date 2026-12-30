import { useState, type CSSProperties } from "react";
import {
  IconChevronLeft, IconChevronRight, IconListDetails, IconPlayerPause, IconPlayerPlay, IconProgress, IconX,
} from "@tabler/icons-react";
import { useAppState, useAppDispatch } from "../store";
import type { WsClient } from "../ws/client";
import type { Job } from "../ws/types";
import { cancelJobWithPartialPrompt } from "../utils/jobCancel";
import { jobProgressPercent } from "../utils/jobProgress";
import { usePanelFocusReturnOnRemoval } from "../hooks/useFocusReturn";
import { SearchProgressBar } from "./SearchProgressBar";

const VISIBLE = 5;

function jobTypeLabel(job: Job) {
  switch (job.kind) {
    case "search": return "Search";
    case "outgoing-transfer": return `Outgoing ${job.jobId.replace(/^job-/, "#")}`;
    case "remote-manifest": return "Remote Sync";
    case "sync-bro": return "Sync Bro";
    case "fedup-bro": return "Fedup Bro";
    default: return job.type.charAt(0).toUpperCase() + job.type.slice(1);
  }
}

function jobLabel(job: Job) {
  if (job.kind !== "file-op") return jobTypeLabel(job);
  const target = job.files.length > 1 ? `${job.files.length} items` : job.files[0]?.name;
  if (!target) return jobTypeLabel(job);
  const destination = job.destPath ? ` to ${job.destPath}` : "";
  switch (job.type) {
    case "copy": return `Copying ${target}${destination}`;
    case "move": return `Moving ${target}${destination}`;
    case "delete": return `Deleting ${target}`;
    default: return jobTypeLabel(job);
  }
}

function jobStatus(job: Job) {
  if (job.state === "Queued") return "Queued";
  if (job.state === "AwaitingDecision") return "Needs input";
  if (job.paused) return "Paused";
  if (job.kind !== "search") return undefined;
  if (job.state !== "Running") return job.state;
  return job.searchEstimatedPercent === undefined ? "Searching…" : `Estimated ${job.searchEstimatedPercent}%`;
}

export function JobsBar({ client, onOpenJobsView }: { client: WsClient; onOpenJobsView: () => void }) {
  const state = useAppState();
  const returnFocusRef = usePanelFocusReturnOnRemoval(state.focus);
  const dispatch = useAppDispatch();
  const [scrollIndex, setScrollIndex] = useState(0);
  const queuedJobIds = new Set(state.jobQueue.jobIds);
  const queueActiveJob = state.jobQueue.activeJobId ? state.jobs[state.jobQueue.activeJobId] : undefined;
  const queueTotal = state.jobQueue.completedCount + state.jobQueue.jobIds.length;
  const queueCurrent = queueTotal > 0 ? state.jobQueue.completedCount + 1 : 0;

  const activeJobs = Object.values(state.jobs).filter(
    (j) =>
      !queuedJobIds.has(j.jobId) &&
      (j.state === "Queued" ||
        j.state === "Running" ||
        j.state === "AwaitingDecision" ||
        (j.kind === "search" &&
          (j.state === "Completed" || j.state === "Cancelled" || j.state === "Failed")))
  );

  if (activeJobs.length === 0 && queueTotal === 0) return null;

  const clamped = Math.min(scrollIndex, Math.max(0, activeJobs.length - VISIBLE));
  const visible = activeJobs.slice(clamped, clamped + VISIBLE);
  const canLeft = clamped > 0;
  const canRight = clamped + VISIBLE < activeJobs.length;

  const onWheel = (e: React.WheelEvent) => {
    if (activeJobs.length <= VISIBLE) return;
    e.preventDefault();
    const delta = e.deltaY !== 0 ? e.deltaY : e.deltaX;
    setScrollIndex(Math.max(0, Math.min(activeJobs.length - VISIBLE, clamped + (delta > 0 ? 1 : -1))));
  };

  return (
    <div className="jobs-bar" onWheel={onWheel} onMouseDown={(event) => event.preventDefault()}>
      <button
        className="jobs-bar__arrow"
        title="Previous jobs"
        aria-label="Previous jobs"
        ref={returnFocusRef}
        disabled={!canLeft}
        onClick={() => setScrollIndex(clamped - 1)}
      >
        <IconChevronLeft size={14} aria-hidden />
      </button>

      <div className="jobs-bar__window">
        {queueTotal > 0 && (
          <div className="jobs-bar__job jobs-bar__job--queue" role="group" aria-label="Job queue">
            <button
              className="jobs-bar__job-open"
              ref={returnFocusRef}
              disabled={!queueActiveJob}
              onClick={() => {
                if (queueActiveJob) dispatch({ type: "SET_ACTIVE_JOB", jobId: queueActiveJob.jobId });
              }}
              title="Open current queued job"
            >
              <span className="jobs-bar__job-label">
                Queue{queueActiveJob ? `: ${jobTypeLabel(queueActiveJob)}` : ""}
              </span>
              <span className="jobs-bar__job-pct">{queueCurrent} / {queueTotal}</span>
            </button>
            <button
              className="jobs-bar__job-action jobs-bar__job-close"
              ref={returnFocusRef}
              disabled={!queueActiveJob}
              title="Abort current queued job"
              aria-label="Abort current queued job"
              onClick={() => {
                if (queueActiveJob) cancelJobWithPartialPrompt(client, state, queueActiveJob);
              }}
            >
              <IconX size={16} aria-hidden />
            </button>
            <button
              className="jobs-bar__job-action"
              ref={returnFocusRef}
              title="Manage queue"
              aria-label="Manage queue"
              onClick={onOpenJobsView}
            >
              <IconListDetails size={16} aria-hidden />
            </button>
          </div>
        )}

        {visible.map((job) => {
          const isActive = job.jobId === state.activeJobId;
          const search = job.kind === "search";
          const searchRunning = search && job.state === "Running";
          const discard = search && !searchRunning && job.state !== "Queued";
          const closeLabel = discard ? "Discard results" : "Cancel job";
          const pauseLabel = job.paused ? "Resume job" : "Pause job";
          const label = jobLabel(job);
          const status = jobStatus(job);
          const showProgress = !search && job.state !== "Queued";
          const pct = showProgress ? jobProgressPercent(job.progress) : undefined;

          return (
            <div
              key={job.jobId}
              role="group"
              aria-label={label}
              data-testid="job-chip"
              data-job-id={job.jobId}
              data-job-kind={job.kind}
              data-job-state={job.state}
              className={`jobs-bar__job${isActive ? " jobs-bar__job--active" : ""}`}
              style={pct === undefined ? undefined : { "--job-progress": `${pct}%` } as CSSProperties}
            >
              <div className="jobs-bar__job-body">
                <button
                  className="jobs-bar__job-open"
                  data-testid="job-open"
                  ref={returnFocusRef}
                  title={searchRunning ? job.searchCurrentPath : label}
                  onClick={() => dispatch({ type: "SET_ACTIVE_JOB", jobId: job.jobId })}
                >
                  <span className="jobs-bar__job-summary">
                    {!search && <IconProgress size={16} aria-hidden />}
                    <span className="jobs-bar__job-label">{label}</span>
                    {status && <span className="jobs-bar__job-pct">{status}</span>}
                    {pct !== undefined && <span className="jobs-bar__job-pct jobs-bar__job-pct--numeric">{pct}%</span>}
                    {search && job.searchMatched !== undefined && (
                      <span className="jobs-bar__job-pct">{job.searchMatched} hits</span>
                    )}
                  </span>
                  {searchRunning && (
                    <span className="jobs-bar__search-path" data-testid="search-current-folder" title={job.searchCurrentPath}>
                      {job.searchCurrentPath ? `Scanning: ${job.searchCurrentPath}` : "Searching…"}
                    </span>
                  )}
                </button>
                {search && (searchRunning || job.searchEstimatedPercent !== undefined) && (
                  <SearchProgressBar percent={job.searchEstimatedPercent} running={searchRunning} />
                )}
                {showProgress && (
                  <span
                    className="jobs-bar__job-progress"
                    data-testid="job-progress"
                    role="progressbar"
                    aria-label={label}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={pct}
                  />
                )}
              </div>
              {job.supportsPause && job.state === "Running" && (
                <button
                  className="jobs-bar__job-action"
                  data-testid="job-pause-toggle"
                  ref={returnFocusRef}
                  title={pauseLabel}
                  aria-label={pauseLabel}
                  onClick={() => client.sendIntent(job.paused ? "ResumeJob" : "PauseJob", undefined, { jobId: job.jobId })}
                >
                  {job.paused ? <IconPlayerPlay size={16} aria-hidden /> : <IconPlayerPause size={16} aria-hidden />}
                </button>
              )}
              <button
                className="jobs-bar__job-action jobs-bar__job-close"
                ref={returnFocusRef}
                title={closeLabel}
                aria-label={closeLabel}
                onClick={() => {
                  if (discard) {
                    client.sendIntent("RemoveSearchSource", undefined, { sourceId: job.searchSourceId });
                  } else {
                    cancelJobWithPartialPrompt(client, state, job);
                  }
                }}
              >
                <IconX size={16} aria-hidden />
              </button>
            </div>
          );
        })}
      </div>

      <button
        className="jobs-bar__arrow"
        title="Next jobs"
        aria-label="Next jobs"
        ref={returnFocusRef}
        disabled={!canRight}
        onClick={() => setScrollIndex(clamped + 1)}
      >
        <IconChevronRight size={14} aria-hidden />
      </button>
    </div>
  );
}
