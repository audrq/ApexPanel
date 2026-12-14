$ErrorActionPreference = 'Stop'

Write-Host 'Çalışan ApexPanel süreçleri kapatılıyor...'
$surecler = @(Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue)
if ($surecler.Count -gt 0) {
    $surecler | Stop-Process -Force -ErrorAction SilentlyContinue
    $surecler | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
    $sayac = 0
    while ((Get-Process -Name 'apexpanel' -ErrorAction SilentlyContinue) -and $sayac -lt 50) {
        Start-Sleep -Milliseconds 200
        $sayac = $sayac + 1
    }
}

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
