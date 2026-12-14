$ErrorActionPreference = 'Stop'

$kok = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$surumDosyasi = Join-Path $kok 'crates\apexpanel\Cargo.toml'

$surum = $null
$bolum = $null
foreach ($satir in [IO.File]::ReadAllLines($surumDosyasi)) {
    $temiz = $satir.Trim()
    if ($temiz.StartsWith('[')) {
        $bolum = $temiz
        continue
    }
    if ($bolum -eq '[package]') {
        if ($temiz -match '^version\s*=\s*"([^"]+)"') {
            $surum = $Matches[1]
            break
        }
    }
}
if ([string]::IsNullOrWhiteSpace($surum)) {
    throw "Sürüm, crates\apexpanel\Cargo.toml içindeki [package] bölümünde bulunamadı: $surumDosyasi"
}

Push-Location -LiteralPath $kok
try {
    cargo build --release -p apexpanel
    if ($LASTEXITCODE -ne 0) {
        throw "Derleme başarısız oldu (çıkış kodu: $LASTEXITCODE)."
    }
} finally {
    Pop-Location
}

$exeKaynak = Join-Path $kok 'target\release\apexpanel.exe'
if (-not (Test-Path -LiteralPath $exeKaynak -PathType Leaf)) {
    throw "Derleme çıktısı bulunamadı: $exeKaynak"
}

$geciciKlasor = Join-Path ([IO.Path]::GetTempPath()) ('ApexPanel-paket-' + [Guid]::NewGuid().ToString('N'))
$distKlasor = Join-Path $kok 'dist'
New-Item -ItemType Directory -Force -Path $geciciKlasor | Out-Null
New-Item -ItemType Directory -Force -Path $distKlasor | Out-Null

try {
    Copy-Item -LiteralPath $exeKaynak -Destination (Join-Path $geciciKlasor 'apexpanel.exe')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'kur.ps1') -Destination (Join-Path $geciciKlasor 'kur.ps1')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'kur.cmd') -Destination (Join-Path $geciciKlasor 'kur.cmd')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'kaldir.ps1') -Destination (Join-Path $geciciKlasor 'kaldir.ps1')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'kaldir.cmd') -Destination (Join-Path $geciciKlasor 'kaldir.cmd')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'KULLANIM.md') -Destination (Join-Path $geciciKlasor 'KULLANIM.md')

    $zipYolu = Join-Path $distKlasor ('ApexPanel-' + $surum + '.zip')
    Compress-Archive -Path (Join-Path $geciciKlasor '*') -DestinationPath $zipYolu -Force
} finally {
    if (Test-Path -LiteralPath $geciciKlasor) {
        Remove-Item -LiteralPath $geciciKlasor -Recurse -Force
    }
}

$paket = Get-Item -LiteralPath $zipYolu
Write-Host ('Paket oluşturuldu: ' + $zipYolu)
Write-Host ('Boyutu: ' + $paket.Length + ' bayt')
