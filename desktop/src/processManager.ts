import { spawn, ChildProcess, execFile } from 'child_process';
import fs from 'fs';
import net from 'net';
import path from 'path';

export class ProcessManager {
  private backendProcess: ChildProcess | null = null;
  private backendPid: number | null = null;
  private managedOllamaProcess: ChildProcess | null = null;
  private managedOllamaPid: number | null = null;
  private backendPort: number = 8765;
  private sessionToken: string = '';
  private isShuttingDown: boolean = false;

  // Strict ownership tracking: only PIDs explicitly spawned by NEXUS are registered and terminable.
  // NEXUS must NEVER terminate external or unverified processes such as an independently running Ollama service.
  private ownedPids: Set<number> = new Set();

  public isOwnedProcess(pid: number): boolean {
    return this.ownedPids.has(pid);
  }

  public registerOwnedProcess(pid: number): void {
    this.ownedPids.add(pid);
  }

  public unregisterOwnedProcess(pid: number): void {
    this.ownedPids.delete(pid);
  }

  public getOwnedPids(): number[] {
    return Array.from(this.ownedPids);
  }

  public getBackendPort(): number {
    return this.backendPort;
  }

  public getBackendBaseUrl(): string {
    return `http://127.0.0.1:${this.backendPort}`;
  }

  private async findAvailablePort(preferredPort: number = 8765): Promise<number> {
    const tryListen = (port: number): Promise<number> =>
      new Promise((resolve, reject) => {
        const srv = net.createServer();
        srv.unref();
        srv.once('error', (err) => {
          reject(err);
        });
        srv.listen(port, '127.0.0.1', () => {
          const addr = srv.address();
          const chosen = addr && typeof addr === 'object' ? addr.port : port;
          srv.close((closeErr) => (closeErr ? reject(closeErr) : resolve(chosen)));
        });
      });

    try {
      return await tryListen(preferredPort);
    } catch (_) {
      return await tryListen(0);
    }
  }

  public async startBackend(
    baseDir: string,
    sessionToken: string = '',
    pythonExecutable: string = 'python'
  ): Promise<boolean> {
    this.sessionToken = sessionToken;
    this.isShuttingDown = false;

    const rustExe = path.join(baseDir, 'rust', 'target', 'release', 'nexus-api.exe');
    const engineEnv = (process.env.NEXUS_BACKEND_ENGINE || '').trim().toLowerCase();
    const useRustPrimary = engineEnv !== 'python' && fs.existsSync(rustExe);

    if (useRustPrimary) {
      const sidecarPort = await this.findAvailablePort(8766);
      const sidecarOk = await this.spawnPythonBackend(baseDir, sidecarPort, sessionToken, pythonExecutable);
      if (!sidecarOk) {
        console.warn('[ProcessManager] Python sidecar failed to start; falling back cleanly.');
      }
      const primaryPort = await this.findAvailablePort(8765);
      this.backendPort = primaryPort;
      return this.spawnRustPrimary(baseDir, rustExe, primaryPort, sidecarPort, sessionToken);
    }

    const chosenPort = await this.findAvailablePort(8765);
    this.backendPort = chosenPort;
    return this.spawnPythonBackend(baseDir, chosenPort, sessionToken, pythonExecutable);
  }

  private spawnRustPrimary(
    baseDir: string,
    rustExe: string,
    chosenPort: number,
    sidecarPort: number,
    sessionToken: string
  ): Promise<boolean> {
    const baseUrl = `http://127.0.0.1:${chosenPort}`;
    return new Promise((resolve) => {
      let settled = false;
      const settle = (ok: boolean) => {
        if (settled) return;
        settled = true;
        resolve(ok);
      };
      console.log(`[ProcessManager] Spawning Rust PRIMARY backend on ${baseUrl} (sidecar 127.0.0.1:${sidecarPort})`);
      const proc = spawn(rustExe, [], {
        cwd: baseDir,
        windowsHide: true,
        env: {
          ...process.env,
          NEXUS_PORT: String(chosenPort),
          NEXUS_DATA_DIR: path.join(baseDir, 'backend', 'data'),
          NEXUS_PYTHON_SIDECAR_ADDR: `127.0.0.1:${sidecarPort}`,
          ...(sessionToken ? { NEXUS_SESSION_TOKEN: sessionToken } : {}),
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      this.backendProcess = proc;
      if (proc.pid) {
        this.backendPid = proc.pid;
        this.registerOwnedProcess(proc.pid);
        console.log(`[ProcessManager] Rust backend PID ${proc.pid} registered as NEXUS-owned.`);
      }
      const healthInterval = setInterval(async () => {
        if (settled || !proc.pid) {
          clearInterval(healthInterval);
          return;
        }
        try {
          const res = await fetch(`${baseUrl}/api/system/health`);
          if (res.ok) {
            clearInterval(healthInterval);
            settle(true);
          }
        } catch {}
      }, 80);
      proc.on('error', () => {
        clearInterval(healthInterval);
        settle(false);
      });
      proc.on('exit', () => {
        clearInterval(healthInterval);
        if (this.backendPid === proc.pid) {
          this.backendPid = null;
        }
        if (proc.pid) this.unregisterOwnedProcess(proc.pid);
        settle(false);
      });
      setTimeout(() => {
        clearInterval(healthInterval);
        settle(Boolean(proc.pid));
      }, 4000);
    });
  }

  private spawnPythonBackend(
    baseDir: string,
    chosenPort: number,
    sessionToken: string = '',
    pythonExecutable: string = 'python'
  ): Promise<boolean> {
    const baseUrl = `http://127.0.0.1:${chosenPort}`;

    return new Promise((resolve) => {
      const args = ['-m', 'uvicorn', 'app.main:app', '--host', '127.0.0.1', '--port', String(chosenPort)];
      let settled = false;
      let fallbackTimer: NodeJS.Timeout | null = null;

      const settle = (ok: boolean) => {
        if (settled) return;
        settled = true;
        if (fallbackTimer) {
          clearTimeout(fallbackTimer);
          fallbackTimer = null;
        }
        resolve(ok);
      };

      console.log(`[ProcessManager] Spawning NEXUS Backend on ${baseUrl}: ${pythonExecutable} ${args.join(' ')}`);

      const proc = spawn(pythonExecutable, args, {
        cwd: path.join(baseDir, 'backend'),
        windowsHide: true,
        env: {
          ...process.env,
          PYTHONUNBUFFERED: '1',
          NEXUS_PORT: String(chosenPort),
          ...(sessionToken ? { NEXUS_SESSION_TOKEN: sessionToken } : {})
        },
        stdio: ['ignore', 'pipe', 'pipe']
      });
      this.backendProcess = proc;

      // Poll loopback health + verify session token ownership so we never bind to a mismatched orphan process
      const healthInterval = setInterval(async () => {
        if (settled || !this.backendProcess) {
          clearInterval(healthInterval);
          return;
        }
        try {
          const res = await fetch(`${baseUrl}/api/system/health`);
          if (!res.ok) return;
          if (sessionToken) {
            const authRes = await fetch(`${baseUrl}/api/resources/limits`, {
              headers: { 'X-NEXUS-Token': sessionToken }
            });
            if (!authRes.ok) return;
          }
          clearInterval(healthInterval);
          settle(true);
        } catch (_) {}
      }, 200);

      if (proc.pid) {
        this.backendPid = proc.pid;
        this.registerOwnedProcess(proc.pid);
        console.log(`[ProcessManager] Backend running with PID: ${this.backendPid} (Registered as NEXUS-owned)`);
      }

      proc.on('error', (err) => {
        console.error(`[ProcessManager] Failed to spawn NEXUS Backend: ${err.message}`);
        if (this.backendPid) {
          this.unregisterOwnedProcess(this.backendPid);
        }
        this.backendProcess = null;
        this.backendPid = null;
        settle(false);
      });

      proc.stdout?.on('data', (data) => {
        const msg = data.toString();
        if (msg.includes('Application startup complete') || msg.includes('Uvicorn running')) {
          settle(true);
        }
      });

      proc.stderr?.on('data', (data) => {
        const err = data.toString();
        if (err.includes('Application startup complete') || err.includes('Uvicorn running')) {
          settle(true);
        }
      });

      proc.on('exit', (code) => {
        console.log(`[ProcessManager] Backend process exited with code ${code}`);
        if (this.backendPid) {
          this.unregisterOwnedProcess(this.backendPid);
        }
        this.backendProcess = null;
        this.backendPid = null;
        settle(code === 0);
      });

      // Fallback timeout: resolve after 5s if spawn succeeded and process is running
      fallbackTimer = setTimeout(() => {
        clearInterval(healthInterval);
        settle(Boolean(this.backendProcess && this.backendPid));
      }, 5000);
    });
  }

  public async ensureLocalOllamaRunning(baseDir: string, timeoutMs: number = 9000): Promise<boolean> {
    const isReachable = async (): Promise<boolean> => {
      try {
        const res = await fetch('http://127.0.0.1:11434/api/version', {
          signal: AbortSignal.timeout(1200),
        });
        return res.ok;
      } catch {
        return false;
      }
    };

    // Never spawn a second server or take ownership if an external Ollama is already running.
    if (await isReachable()) {
      return true;
    }

    if (!this.managedOllamaProcess || this.managedOllamaProcess.killed) {
      const bundledExe = path.join(baseDir, 'olama', 'ollama.exe');
      const ollamaCmd = process.platform === 'win32' && fs.existsSync(bundledExe) ? bundledExe : 'ollama';
      console.log(`[ProcessManager] Starting managed local Ollama server on-demand: ${ollamaCmd} serve`);
      try {
        const proc = spawn(ollamaCmd, ['serve'], {
          windowsHide: true,
          stdio: ['ignore', 'ignore', 'ignore'],
        });
        this.managedOllamaProcess = proc;
        if (proc.pid) {
          this.managedOllamaPid = proc.pid;
          this.registerOwnedProcess(proc.pid);
          console.log(`[ProcessManager] Managed Ollama PID ${proc.pid} registered as NEXUS-owned.`);
        }
        proc.on('error', (err) => {
          console.warn(`[ProcessManager] Managed Ollama spawn failed: ${err.message}`);
          if (this.managedOllamaPid) {
            this.unregisterOwnedProcess(this.managedOllamaPid);
          }
          this.managedOllamaProcess = null;
          this.managedOllamaPid = null;
        });
        proc.on('exit', () => {
          if (this.managedOllamaPid) {
            this.unregisterOwnedProcess(this.managedOllamaPid);
          }
          this.managedOllamaProcess = null;
          this.managedOllamaPid = null;
        });
      } catch {
        return false;
      }
    }

    const deadline = Date.now() + Math.max(1000, timeoutMs);
    while (Date.now() < deadline) {
      if (await isReachable()) {
        return true;
      }
      await new Promise((r) => setTimeout(r, 250));
    }
    return isReachable();
  }

  public terminateOwnedProcess(pid: number): Promise<boolean> {
    if (!this.isOwnedProcess(pid)) {
      console.warn(`[ProcessManager] Skipped termination for PID ${pid}: ownership could not be verified.`);
      return Promise.resolve(false);
    }

    this.unregisterOwnedProcess(pid);

    if (process.platform === 'win32') {
      return new Promise((resolve) => {
        execFile('taskkill', ['/F', '/T', '/PID', String(pid)], { timeout: 1500, windowsHide: true }, (err) => {
          if (!err) {
            console.log(`[ProcessManager] Force terminated NEXUS-owned process tree PID ${pid}`);
            resolve(true);
            return;
          }
          // Fallback if taskkill is unavailable or blocked (e.g. restricted sandbox)
          try {
            process.kill(pid, 'SIGKILL');
            console.log(`[ProcessManager] Terminated NEXUS-owned PID ${pid} via process.kill fallback`);
            resolve(true);
          } catch (_) {
            resolve(false);
          }
        });
      });
    }

    try {
      process.kill(pid, 'SIGKILL');
      return Promise.resolve(true);
    } catch (_) {
      return Promise.resolve(false);
    }
  }

  public async stopAll(): Promise<void> {
    if (this.isShuttingDown) return;
    this.isShuttingDown = true;
    console.log('[ProcessManager] Cleaning up NEXUS-owned processes...');

    // 1. Attempt graceful HTTP shutdown and model unloading
    try {
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), 1200);
      await fetch(`${this.getBackendBaseUrl()}/api/system/shutdown`, {
        method: 'POST',
        headers: {
          ...(this.sessionToken ? { 'X-NEXUS-Token': this.sessionToken } : {}),
          'X-NEXUS-Confirm': 'shutdown'
        },
        signal: controller.signal
      }).catch(() => {});
      clearTimeout(timeout);
    } catch (_) {
      // Ignore network errors during shutdown
    }

    // 2. Strict ownership verification: terminate only explicitly tracked NEXUS-owned PIDs and await exit.
    // NEVER terminate independently running external services like Ollama.
    const pidsToStop = new Set<number>(this.getOwnedPids());
    if (this.backendPid) {
      pidsToStop.add(this.backendPid);
      this.backendPid = null;
    }
    if (this.managedOllamaPid) {
      pidsToStop.add(this.managedOllamaPid);
      this.managedOllamaPid = null;
    }

    for (const pid of pidsToStop) {
      await this.terminateOwnedProcess(pid);
    }
    this.backendProcess = null;
    this.managedOllamaProcess = null;
  }
}
