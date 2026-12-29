//! Pure-Rust offline Windows OCR (`Windows.Media.Ocr`) bridge (Step 6.4).
//!
//! Captures the primary screen (or reads an existing image file) and runs
//! Windows' built-in offline OCR engine via a temporary `.ps1` file invoked
//! with `powershell -File`, returning text + bounding boxes with zero Python.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrWordBox {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrObserveResponse {
    pub ok: bool,
    pub engine: String,
    pub text: String,
    pub lines: Vec<String>,
    pub boxes: Vec<OcrWordBox>,
    pub error: Option<String>,
}

const OCR_SCRIPT: &str = r#"
param([Parameter(Mandatory=$true)][string]$ImagePath)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType=WindowsRuntime]
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType=WindowsRuntime]
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
function Await($op, $type) {
    $t = $asTaskGeneric.MakeGenericMethod($type).Invoke($null, @($op))
    $t.Wait(-1) | Out-Null
    return $t.Result
}
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($ImagePath)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
$lines = @()
$boxes = @()
foreach ($line in $result.Lines) {
    $lines += $line.Text
    foreach ($word in $line.Words) {
        $r = $word.BoundingRect
        $boxes += [PSCustomObject]@{
            text = $word.Text
            x = [int][math]::Round($r.X)
            y = [int][math]::Round($r.Y)
            width = [int][math]::Round($r.Width)
            height = [int][math]::Round($r.Height)
        }
    }
}
[PSCustomObject]@{
    text = $result.Text
    lines = $lines
    boxes = $boxes
} | ConvertTo-Json -Depth 4 -Compress
"#;

const CAPTURE_AND_OCR_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $bounds.Width, $bounds.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
$tmpImg = Join-Path $env:TEMP ("nexus_ocr_" + [guid]::NewGuid().ToString("N") + ".png")
$bmp.Save($tmpImg, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose()
$bmp.Dispose()
try {
    Write-Output $tmpImg
} catch {
    throw $_
}
"#;

pub fn observe_image_file(image_path: &Path) -> OcrObserveResponse {
    if !cfg!(windows) {
        return OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some("Windows.Media.Ocr is only available on Windows".into()),
        };
    }
    if !image_path.exists() {
        return OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some(format!("Image not found: {}", image_path.display())),
        };
    }
    let script_path = std::env::temp_dir().join(format!(
        "nexus_ocr_run_{}.ps1",
        std::process::id()
    ));
    if let Err(e) = std::fs::write(&script_path, OCR_SCRIPT) {
        return OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some(format!("Failed to write OCR script: {e}")),
        };
    }

    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        &script_path.to_string_lossy(),
        "-ImagePath",
        &image_path.to_string_lossy(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .output();
    let _ = std::fs::remove_file(&script_path);

    let out = match output {
        Ok(o) if o.status.success() => o.stdout,
        Ok(o) => {
            return OcrObserveResponse {
                ok: false,
                engine: "windows_media_ocr".into(),
                text: String::new(),
                lines: vec![],
                boxes: vec![],
                error: Some(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            };
        }
        Err(e) => {
            return OcrObserveResponse {
                ok: false,
                engine: "windows_media_ocr".into(),
                text: String::new(),
                lines: vec![],
                boxes: vec![],
                error: Some(format!("Failed to launch PowerShell OCR: {e}")),
            };
        }
    };

    let parsed: serde_json::Value = match serde_json::from_slice(&out) {
        Ok(v) => v,
        Err(e) => {
            return OcrObserveResponse {
                ok: false,
                engine: "windows_media_ocr".into(),
                text: String::new(),
                lines: vec![],
                boxes: vec![],
                error: Some(format!("Failed to parse OCR JSON: {e}")),
            };
        }
    };

    let text = parsed
        .get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let lines = parsed
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();
    let boxes = parsed
        .get("boxes")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<OcrWordBox>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

    OcrObserveResponse {
        ok: true,
        engine: "windows_media_ocr".into(),
        text,
        lines,
        boxes,
        error: None,
    }
}

pub fn observe_primary_screen() -> OcrObserveResponse {
    if !cfg!(windows) {
        return OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some("Screen OCR is only available on Windows".into()),
        };
    }
    let cap_script = std::env::temp_dir().join(format!(
        "nexus_cap_{}.ps1",
        std::process::id()
    ));
    if let Err(e) = std::fs::write(&cap_script, CAPTURE_AND_OCR_SCRIPT) {
        return OcrObserveResponse {
            ok: false,
            engine: "windows_media_ocr".into(),
            text: String::new(),
            lines: vec![],
            boxes: vec![],
            error: Some(format!("Failed to write capture script: {e}")),
        };
    }
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        &cap_script.to_string_lossy(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output();
    let _ = std::fs::remove_file(&cap_script);

    let img_path = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Ok(o) => {
            return OcrObserveResponse {
                ok: false,
                engine: "windows_media_ocr".into(),
                text: String::new(),
                lines: vec![],
                boxes: vec![],
                error: Some(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            };
        }
        Err(e) => {
            return OcrObserveResponse {
                ok: false,
                engine: "windows_media_ocr".into(),
                text: String::new(),
                lines: vec![],
                boxes: vec![],
                error: Some(format!("Screen capture failed: {e}")),
            };
        }
    };

    let p = Path::new(&img_path);
    let res = observe_image_file(p);
    let _ = std::fs::remove_file(p);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_image_returns_structured_error() {
        let res = observe_image_file(Path::new("C:\\nonexistent\\nexus_missing_12345.png"));
        assert!(!res.ok);
        assert!(res.error.is_some());
    }
}
