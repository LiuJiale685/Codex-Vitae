# Capture Codex Vitae desktop window screenshots (Stage 2 evidence).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File reports\stage-2\tools\capture-window.ps1 `
#       -OutDir reports\stage-2\artifacts -Prefix ui -Count 10 -IntervalMs 3500
#
# Notes:
# - Uses PrintWindow(PW_RENDERFULLCONTENT=2), which works for WebView2 windows and does
#   not require the window to be topmost.
# - If the current session has no interactive desktop the window handle will be missing;
#   the script then fails explicitly and the report records "screenshot unavailable"
#   instead of fabricating a placeholder image.

param(
    [string]$OutDir = "reports/stage-2/artifacts",
    [string]$Prefix = "ui",
    [int]$Count = 8,
    [int]$IntervalMs = 2500,
    [string]$TitleLike = "Codex Vitae"
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class WinCap {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int cmd);
}
"@

function Get-AppWindow {
    param([string]$Like)
    $procs = Get-Process | Where-Object {
        $_.MainWindowHandle -ne 0 -and $_.MainWindowTitle -like "*$Like*"
    }
    if (-not $procs) { return [IntPtr]::Zero }
    return $procs[0].MainWindowHandle
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$hwnd = Get-AppWindow -Like $TitleLike
if ($hwnd -eq [IntPtr]::Zero) {
    Write-Error "No visible window matching '$TitleLike' found. The session may have no interactive desktop; screenshots unavailable."
    exit 3
}

[void][WinCap]::ShowWindow($hwnd, 9)   # SW_RESTORE
[void][WinCap]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 400

for ($i = 1; $i -le $Count; $i++) {
    $rect = New-Object WinCap+RECT
    if (-not [WinCap]::GetWindowRect($hwnd, [ref]$rect)) {
        Write-Error "GetWindowRect failed"
        exit 4
    }
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    if ($w -le 0 -or $h -le 0) {
        Write-Error "Invalid window rect: $w x $h"
        exit 5
    }
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [WinCap]::PrintWindow($hwnd, $hdc, 2)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    if (-not $ok) {
        Write-Warning "PrintWindow returned false (shot $i); saving anyway"
    }
    $path = Join-Path $OutDir ("{0}-{1:d2}.png" -f $Prefix, $i)
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Write-Output "saved $path ($w x $h)"
    if ($i -lt $Count) { Start-Sleep -Milliseconds $IntervalMs }
}
