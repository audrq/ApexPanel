$ErrorActionPreference = 'Stop'

$exeKaynak = Join-Path $PSScriptRoot 'apexpanel.exe'
if (-not (Test-Path -LiteralPath $exeKaynak -PathType Leaf)) {
    throw "apexpanel.exe, kurulum betiğinin yanında bulunamadı: $exeKaynak"
}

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

$hedefKlasor = "$env:LOCALAPPDATA\Programs\ApexPanel"
New-Item -ItemType Directory -Force -Path $hedefKlasor | Out-Null

$kuruluExe = Join-Path $hedefKlasor 'apexpanel.exe'
$ilkKurulum = -not (Test-Path -LiteralPath $kuruluExe)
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
# Yalnızca ilk kurulumda: güncellemede kullanıcının seçimi korunur.
if ($ilkKurulum -and (Test-Path -LiteralPath $configYolu -PathType Leaf)) {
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

# İnternetten gelen dosya işareti kurulu kopyada kalmasın (SmartScreen).
Get-ChildItem -LiteralPath $hedefKlasor -File | Unblock-File
# Eski bir yolu gösteren kayıt silinir; program açılışta kurulu yolu kendisi yazar.
Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'ApexPanel' -ErrorAction SilentlyContinue

Write-Host 'ApexPanel kuruldu ve başlatılıyor.'
Start-Process -FilePath $kuruluExe -WorkingDirectory $hedefKlasor
