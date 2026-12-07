import { afterEach } from 'bun:test';
import { spawn } from 'node:child_process';

export const SUBPROCESS_TIMEOUT_MS = 10_000;
export const STREAM_CLOSE_TIMEOUT_MS = 500;
export const PROCESS_GROUP_REAP_TIMEOUT_MS = 2_000;
export const TEST_TIMEOUT_MS = 30_000;

export type RunCheckedOptions = {
  cwd?: string;
  env?: Record<string, string>;
  timeoutMs?: number;
  allowFailure?: boolean;
  label?: string;
};

export type RunCheckedResult = {
  status: number | null;
  signal: NodeJS.Signals | null;
  stdout: string;
  stderr: string;
  detail: string;
};

export function isProcessGroupAlive(pgid: number): boolean {
  try {
    process.kill(-pgid, 0);
    return true;
  } catch (err) {
    return (err as NodeJS.ErrnoException).code !== 'ESRCH';
  }
}

export function killProcessGroup(pgid: number, signal: NodeJS.Signals) {
  try {
    process.kill(-pgid, signal);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'ESRCH') {
      throw err;
    }
  }
}

export const liveProcessGroups = new Set<number>();

export function killLiveProcessGroups(): number[] {
  const survivors: number[] = [];
  for (const pgid of liveProcessGroups) {
    if (isProcessGroupAlive(pgid)) {
      survivors.push(pgid);
      killProcessGroup(pgid, 'SIGKILL');
    }
  }
  return survivors;
}

export function installProcessGroupCleanup() {
  process.on('exit', () => {
    killLiveProcessGroups();
  });
  afterEach(async () => {
    const survivors = killLiveProcessGroups();
    for (const pgid of [...liveProcessGroups]) {
      await terminateAndReapGroup(pgid, `process group ${pgid}`);
    }
    if (survivors.length > 0) {
      throw new Error(`test ended with process groups ${survivors.join(', ')} still running; killed them`);
    }
  });
}

export async function terminateAndReapGroup(pgid: number, shown: string) {
  const deadline = Date.now() + PROCESS_GROUP_REAP_TIMEOUT_MS;
  while (isProcessGroupAlive(pgid)) {
    killProcessGroup(pgid, 'SIGKILL');
    if (Date.now() >= deadline) {
      throw new Error(
        `process group ${pgid} of ${shown} still alive ${PROCESS_GROUP_REAP_TIMEOUT_MS}ms after SIGKILL`
      );
    }
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  liveProcessGroups.delete(pgid);
}

export async function runChecked(
  command: string,
  args: string[],
  options: RunCheckedOptions = {}
): Promise<RunCheckedResult> {
  const {
    cwd,
    env,
    timeoutMs = SUBPROCESS_TIMEOUT_MS,
    allowFailure = false,
    label,
  } = options;
  const shown = label ?? `${command} ${args.join(' ')}`;

  const outcome = await new Promise<{
    status: number | null;
    signal: NodeJS.Signals | null;
    stdout: string;
    stderr: string;
    error?: Error;
    timedOut: boolean;
    pgid?: number;
  }>((resolve) => {
    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    let settled = false;
    let timedOut = false;
    let streamTimer: ReturnType<typeof setTimeout> | undefined;

    const child = spawn(command, args, {
      cwd,
      env,
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const pgid = child.pid;
    if (pgid !== undefined) {
      liveProcessGroups.add(pgid);
    }

    child.stdout?.on('data', (chunk: Buffer) => stdoutChunks.push(chunk));
    child.stderr?.on('data', (chunk: Buffer) => stderrChunks.push(chunk));

    const finish = (
      status: number | null,
      signal: NodeJS.Signals | null,
      error?: Error
    ) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (streamTimer !== undefined) clearTimeout(streamTimer);
      child.stdout?.destroy();
      child.stderr?.destroy();
      resolve({
        status,
        signal,
        stdout: Buffer.concat(stdoutChunks).toString('utf8'),
        stderr: Buffer.concat(stderrChunks).toString('utf8'),
        error,
        timedOut,
        pgid,
      });
    };

    const settleExit = (code: number | null, signal: NodeJS.Signals | null) => {
      const effectiveSignal = timedOut ? (signal ?? 'SIGKILL') : signal;
      const error = timedOut ? new Error(`ETIMEDOUT after ${timeoutMs}ms`) : undefined;
      finish(code, effectiveSignal, error);
    };

    const timer = setTimeout(() => {
      timedOut = true;
      if (pgid !== undefined) {
        killProcessGroup(pgid, 'SIGKILL');
      } else {
        child.kill('SIGKILL');
      }
    }, timeoutMs);

    child.on('error', (error) => {
      finish(null, null, error);
    });

    child.on('exit', (code, signal) => {
      streamTimer = setTimeout(() => settleExit(code, signal), STREAM_CLOSE_TIMEOUT_MS);
    });

    child.on('close', (code, signal) => {
      settleExit(code, signal);
    });
  });

  if (outcome.pgid !== undefined) {
    await terminateAndReapGroup(outcome.pgid, shown);
  }

  const detail = [
    `command=${shown}`,
    `status=${String(outcome.status)}`,
    `signal=${String(outcome.signal)}`,
    outcome.error ? `error=${outcome.error.message}` : '',
    `stderr=${outcome.stderr.trim()}`,
  ]
    .filter(Boolean)
    .join(' | ');

  if (outcome.error) {
    throw new Error(`Subprocess failed or timed out after ${timeoutMs}ms: ${detail}`);
  }
  if (!allowFailure && outcome.status !== 0) {
    throw new Error(`Subprocess exited non-zero: ${detail}`);
  }
  return {
    status: outcome.status,
    signal: outcome.signal,
    stdout: outcome.stdout,
    stderr: outcome.stderr,
    detail,
  };
}
