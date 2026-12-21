param(
    [switch]$SkipTests,
    [switch]$RunLiveBenchmark
)

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir

try {
    Write-Host "=== NEXUS v1.5.0 Release Verification & Packaging ===" -ForegroundColor Cyan

    if (-not $SkipTests) {
        Write-Host "[1/5] Running Desktop tests..." -ForegroundColor Yellow
        npm --prefix desktop test
        if ($LASTEXITCODE -ne 0) { throw "Desktop tests failed." }

        Write-Host "[2/5] Running Frontend typecheck + tests..." -ForegroundColor Yellow
        npm --prefix frontend test
        if ($LASTEXITCODE -ne 0) { throw "Frontend tests failed." }

        Write-Host "[3/5] Running Backend unittest suite..." -ForegroundColor Yellow
        python -m unittest discover -s backend/tests -p "test_*.py" -v
        if ($LASTEXITCODE -ne 0) { throw "Backend tests failed." }
    }

    Write-Host "[4/5] Building production Frontend & Desktop bundles..." -ForegroundColor Yellow
    npm --prefix frontend run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend Vite build failed." }

    npm --prefix desktop run build
    if ($LASTEXITCODE -ne 0) { throw "Desktop TypeScript build failed." }

    $csc = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
    $launcherCs = Join-Path $RootDir "desktop\launcher\NexusLauncher.cs"
    $icoPath = Join-Path $RootDir "desktop\assets\nexus.ico"
    $outExe = Join-Path $RootDir "NEXUS.exe"

    if ((Test-Path $csc) -and (Test-Path $launcherCs)) {
        Write-Host "[5/5] Recompiling native NEXUS.exe launcher..." -ForegroundColor Yellow
        $cscArgs = @("/nologo", "/target:winexe", "/optimize+", "/out:$outExe", "/reference:System.Windows.Forms.dll")
        if (Test-Path $icoPath) {
            $cscArgs += "/win32icon:$icoPath"
        }
        $cscArgs += $launcherCs
        & $csc @cscArgs
        if ($LASTEXITCODE -ne 0) { throw "NEXUS.exe compilation failed." }
        Write-Host "Built launcher: $outExe" -ForegroundColor Green
    } else {
        Write-Warning "Skipping NEXUS.exe recompile (csc.exe or NexusLauncher.cs not found)."
    }

    if ($RunLiveBenchmark) {
        Write-Host "[Optional] Running Phase 5 GGUF hardware benchmark suite..." -ForegroundColor Yellow
        python benchmarks/run_phase5_regression.py --write-report
        if ($LASTEXITCODE -ne 0) { throw "Phase 5 benchmark regression gate failed." }
    }

    Write-Host "=== NEXUS v1.5.0 Release Build Complete ===" -ForegroundColor Green
} finally {
    Pop-Location
}
