# Pencere ekran görüntüsü alma aracı (Windows PowerShell 5.1 uyumlu).
# Kullanım: powershell -NoProfile -File tools\ekran\yakala.ps1 -Baslik ApexPanel -Cikti out.png
param(
    [string]$Baslik = "ApexPanel",
    [Parameter(Mandatory = $true)]
    [string]$Cikti
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

if (-not ("ApexEkranYakala" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class ApexEkranYakala {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(string lpClassName, string lpWindowName);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsIconic(IntPtr hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);

    [DllImport("user32.dll")]
    private static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    public static void EnableDpiAwareness() {
        try {
            // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
            SetProcessDpiAwarenessContext(new IntPtr(-4));
        } catch {
            try {
                SetProcessDPIAware();
            } catch {
            }
        }
    }

    public static bool TryGetBounds(IntPtr hwnd, out RECT rect) {
        // DWMWA_EXTENDED_FRAME_BOUNDS = 9
        if (DwmGetWindowAttribute(hwnd, 9, out rect, Marshal.SizeOf(typeof(RECT))) == 0) {
            return true;
        }
        return GetWindowRect(hwnd, out rect);
    }
}
"@
}

[ApexEkranYakala]::EnableDpiAwareness()

$hwnd = [ApexEkranYakala]::FindWindow([NullString]::Value, $Baslik)
if ($hwnd -eq [IntPtr]::Zero) {
    [Console]::Error.WriteLine("Pencere bulunamadi: $Baslik")
    exit 1
}

if ([ApexEkranYakala]::IsIconic($hwnd)) {
    [void][ApexEkranYakala]::ShowWindow($hwnd, 9)
}
[void][ApexEkranYakala]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 300

$rect = New-Object ApexEkranYakala+RECT
if (-not [ApexEkranYakala]::TryGetBounds($hwnd, [ref]$rect)) {
    [Console]::Error.WriteLine("Pencere boyutu okunamadi: $Baslik")
    exit 1
}

$genislik = $rect.Right - $rect.Left
$yukseklik = $rect.Bottom - $rect.Top
if ($genislik -le 0 -or $yukseklik -le 0) {
    [Console]::Error.WriteLine("Gecersiz pencere boyutu: ${genislik}x${yukseklik}")
    exit 1
}

$klasor = Split-Path -Parent $Cikti
if ($klasor -and -not (Test-Path -LiteralPath $klasor)) {
    New-Item -ItemType Directory -Path $klasor -Force | Out-Null
}

$bmp = New-Object System.Drawing.Bitmap($genislik, $yukseklik)
$g = $null
try {
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bmp.Size)
    $bmp.Save($Cikti, [System.Drawing.Imaging.ImageFormat]::Png)
} finally {
    if ($g -ne $null) { $g.Dispose() }
    $bmp.Dispose()
}
