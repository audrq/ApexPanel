$ErrorActionPreference = 'Stop'

$exeKaynak = Join-Path $PSScriptRoot 'apexpanel.exe'
if (-not (Test-Path -LiteralPath $exeKaynak -PathType Leaf)) {
    throw "apexpanel.exe, kurulum betiğinin yanında bulunamadı: $exeKaynak"
}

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

$hedefKlasor = "$env:LOCALAPPDATA\Programs\ApexPanel"
New-Item -ItemType Directory -Force -Path $hedefKlasor | Out-Null

$kuruluExe = Join-Path $hedefKlasor 'apexpanel.exe'
Copy-Item -LiteralPath $exeKaynak -Destination $kuruluExe -Force

$kaldirPs1 = Join-Path $PSScriptRoot 'kaldir.ps1'
if (Test-Path -LiteralPath $kaldirPs1 -PathType Leaf) {
    Copy-Item -LiteralPath $kaldirPs1 -Destination (Join-Path $hedefKlasor 'kaldir.ps1') -Force
}
$kaldirCmd = Join-Path $PSScriptRoot 'kaldir.cmd'
if (Test-Path -LiteralPath $kaldirCmd -PathType Leaf) {
    Copy-Item -LiteralPath $kaldirCmd -Destination (Join-Path $hedefKlasor 'kaldir.cmd') -Force
}
$kullanimMd = Join-Path $PSScriptRoot 'KULLANIM.md'
if (Test-Path -LiteralPath $kullanimMd -PathType Leaf) {
    Copy-Item -LiteralPath $kullanimMd -Destination (Join-Path $hedefKlasor 'KULLANIM.md') -Force
}

$configYolu = "$env:APPDATA\ApexPanel\config.toml"
if (Test-Path -LiteralPath $configYolu -PathType Leaf) {
    $icerik = [IO.File]::ReadAllText($configYolu)
    $desen = New-Object System.Text.RegularExpressions.Regex '(?m)^autostart\s*=\s*false'
    $yeniIcerik = $desen.Replace($icerik, 'autostart = true', 1)
    if ($yeniIcerik -ne $icerik) {
        [IO.File]::WriteAllText($configYolu, $yeniIcerik, (New-Object System.Text.UTF8Encoding $false))
        Write-Host 'config.toml içinde autostart = true yapıldı.'
    }
}

$kisayolYolu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ApexPanel.lnk"
$kisayolKlasoru = Split-Path -Path $kisayolYolu -Parent
New-Item -ItemType Directory -Force -Path $kisayolKlasoru | Out-Null
$shell = New-Object -ComObject WScript.Shell
$kisayol = $shell.CreateShortcut($kisayolYolu)
$kisayol.TargetPath = $kuruluExe
$kisayol.Arguments = '--ui'
$kisayol.WorkingDirectory = $hedefKlasor
$kisayol.Description = 'ApexPanel ayarları'
$kisayol.Save()

Write-Host 'ApexPanel kuruldu ve başlatılıyor.'
Start-Process -FilePath $kuruluExe
