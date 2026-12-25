<#
.SYNOPSIS
  Phase 3 Benchmark: Compare Ollama (127.0.0.1:11434) vs llama.cpp (127.0.0.1:11435)
  using identical prompt, context length, temperature, and thread caps.
#>
param(
  [string]$OllamaModel = "gemma3:1b",
  [string]$GgufPath = "E:\blob ai\backend\models\gemma3-1b.gguf",
  [string]$Prompt = "Explain what a local-first AI desktop assistant is in 2 concise sentences.",
  [int]$MaxTokens = 96,
  [int]$Threads = 4
)

$ErrorActionPreference = "Stop"

function Test-Ollama {
  Write-Host "`n=== OLLAMA BENCHMARK ($OllamaModel) ===" -ForegroundColor Cyan
  $body = @{
    model = $OllamaModel
    messages = @(@{ role = "user"; content = $Prompt })
    stream = $false
    options = @{ temperature = 0.2; num_predict = $MaxTokens; num_ctx = 2048; num_thread = $Threads }
  } | ConvertTo-Json -Depth 5
  try {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $res = Invoke-RestMethod -Uri "http://127.0.0.1:11434/api/chat" -Method Post -ContentType "application/json" -Body $body -TimeoutSec 90
    $sw.Stop()
    $tok = [int]($res.eval_count)
    $durSec = if ($res.eval_duration) { $res.eval_duration / 1e9 } else { $sw.Elapsed.TotalSeconds }
    $tps = if ($durSec -gt 0) { [math]::Round($tok / $durSec, 1) } else { 0 }
    Write-Host "Latency: $([math]::Round($sw.Elapsed.TotalMilliseconds)) ms | Tokens: $tok | Speed: $tps tok/s"
    Write-Host "Reply: $($res.message.content.Trim())"
  } catch {
    Write-Host "Ollama unavailable: $($_.Exception.Message)" -ForegroundColor Yellow
  }
}

function Test-LlamaCpp {
  Write-Host "`n=== LLAMA.CPP BENCHMARK ($GgufPath) ===" -ForegroundColor Cyan
  if (-not (Test-Path $GgufPath)) {
    Write-Host "GGUF file not found: $GgufPath" -ForegroundColor Yellow
    return
  }
  $exe = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Filter "llama-server.exe" -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
  if (-not $exe) {
    Write-Host "llama-server.exe not found." -ForegroundColor Yellow
    return
  }
  $loadSw = [System.Diagnostics.Stopwatch]::StartNew()
  $proc = Start-Process -FilePath $exe -ArgumentList @("-m", "`"$GgufPath`"", "--host", "127.0.0.1", "--port", "11439", "-t", "$Threads", "-c", "2048", "--no-webui") -PassThru -WindowStyle Hidden
  try {
    $ready = $false
    for ($i = 0; $i -lt 60; $i++) {
      Start-Sleep -Milliseconds 500
      try {
        $h = Invoke-WebRequest -Uri "http://127.0.0.1:11439/health" -UseBasicParsing -TimeoutSec 2
        if ($h.StatusCode -eq 200) { $ready = $true; break }
      } catch {}
    }
    $loadSw.Stop()
    if (-not $ready) {
      Write-Host "llama-server failed to become healthy." -ForegroundColor Red
      return
    }
    $ramMb = [math]::Round((Get-Process -Id $proc.Id).WorkingSet64 / 1MB, 1)
    Write-Host "Load time: $([math]::Round($loadSw.Elapsed.TotalMilliseconds)) ms | RAM (WorkingSet): $ramMb MB"

    $body = @{
      model = "local"
      messages = @(@{ role = "user"; content = $Prompt })
      temperature = 0.2
      max_tokens = $MaxTokens
      stream = $false
    } | ConvertTo-Json -Depth 5
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $res = Invoke-RestMethod -Uri "http://127.0.0.1:11439/v1/chat/completions" -Method Post -ContentType "application/json" -Body $body -TimeoutSec 90
    $sw.Stop()
    $tok = [int]($res.usage.completion_tokens)
    $tps = if ($sw.Elapsed.TotalSeconds -gt 0) { [math]::Round($tok / $sw.Elapsed.TotalSeconds, 1) } else { 0 }
    $ramPeakMb = [math]::Round((Get-Process -Id $proc.Id).PeakWorkingSet64 / 1MB, 1)
    Write-Host "Latency: $([math]::Round($sw.Elapsed.TotalMilliseconds)) ms | Tokens: $tok | Speed: $tps tok/s | Peak RAM: $ramPeakMb MB"
    Write-Host "Reply: $($res.choices[0].message.content.Trim())"
  } finally {
    if ($proc -and -not $proc.HasExited) {
      Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
  }
}

Test-Ollama
Test-LlamaCpp
