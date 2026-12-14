$ErrorActionPreference = 'Stop'

# Önce düzgün kapatma istenir (arka plan cihaza yazıyorsa bitirir); 10 sn sonra hâlâ açıksa zorla kapatılır.
function Stop-ApexPanel {
    if (-not (Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue)) { return }
    Add-Type -Namespace ApexPanel -Name Pencere -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string sinif, string baslik);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr pencere, uint ileti, IntPtr w, IntPtr l);
'@
    Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.CloseMainWindow() }
    $arka = [ApexPanel.Pencere]::FindWindow('ApexPanelHub', [NullString]::Value)
    if ($arka -ne [IntPtr]::Zero) { [void][ApexPanel.Pencere]::PostMessage($arka, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
    $sayac = 0
    while ((Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue) -and $sayac -lt 50) {
        Start-Sleep -Milliseconds 200
        $sayac = $sayac + 1
    }
    Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
}

Write-Host 'Çalışan ApexPanel süreçleri kapatılıyor...'
Stop-ApexPanel

Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'ApexPanel' -ErrorAction SilentlyContinue

$kisayolYolu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ApexPanel.lnk"
if (Test-Path -LiteralPath $kisayolYolu -PathType Leaf) {
    Remove-Item -LiteralPath $kisayolYolu -Force
}

if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw 'LOCALAPPDATA ortam değişkeni boş; kaldırma klasörü belirlenemedi.'
}

$disari = $env:USERPROFILE
if ([string]::IsNullOrWhiteSpace($disari)) {
    $disari = $HOME
}
Set-Location -LiteralPath $disari
[Environment]::CurrentDirectory = $disari

if (Test-Path -LiteralPath "$env:LOCALAPPDATA\Programs\ApexPanel") {
    Remove-Item -LiteralPath "$env:LOCALAPPDATA\Programs\ApexPanel" -Recurse -Force
}

Write-Host 'ApexPanel kaldırıldı.'
Write-Host ('Not: Ayar klasörü ' + "$env:APPDATA\ApexPanel" + ' (%APPDATA%\ApexPanel) silinmedi; dokunulmadı.')
