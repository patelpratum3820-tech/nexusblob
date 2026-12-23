using System;
using System.Diagnostics;
using System.IO;
using System.Windows.Forms;

namespace NexusBlobLauncher
{
    static class Program
    {
        [STAThread]
        static void Main()
        {
            try
            {
                string rootDir = AppDomain.CurrentDomain.BaseDirectory.TrimEnd(
                    Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
                string desktopDir = Path.Combine(rootDir, "desktop");
                string electronExe = Path.Combine(desktopDir, "node_modules", "electron", "dist", "electron.exe");
                string lockFile = Path.Combine(rootDir, "backend", "data", "nexus-backend.lock");

                if (!File.Exists(electronExe))
                {
                    MessageBox.Show(
                        "Could not find Electron executable:\n" + electronExe + "\n\nRun: npm --prefix desktop install",
                        "NexusBlob Launcher",
                        MessageBoxButtons.OK,
                        MessageBoxIcon.Error
                    );
                    return;
                }

                // Clean stale backend lockfile only if nexus-api is not already running.
                if (File.Exists(lockFile) && Process.GetProcessesByName("nexus-api").Length == 0)
                {
                    try { File.Delete(lockFile); } catch { }
                }

                ProcessStartInfo psi = new ProcessStartInfo
                {
                    FileName = electronExe,
                    Arguments = ".",
                    WorkingDirectory = desktopDir,
                    UseShellExecute = false,
                    CreateNoWindow = true,
                };

                psi.EnvironmentVariables["NEXUS_BACKEND_ENGINE"] = "rust";
                if (psi.EnvironmentVariables.ContainsKey("ELECTRON_RUN_AS_NODE"))
                {
                    psi.EnvironmentVariables.Remove("ELECTRON_RUN_AS_NODE");
                }

                Process.Start(psi);
            }
            catch (Exception ex)
            {
                MessageBox.Show(
                    "Failed to launch NexusBlob:\n" + ex.Message,
                    "NexusBlob Launcher",
                    MessageBoxButtons.OK,
                    MessageBoxIcon.Error
                );
            }
        }
    }
}
