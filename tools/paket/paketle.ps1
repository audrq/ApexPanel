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

$distKlasor = Join-Path $kok 'dist'
New-Item -ItemType Directory -Force -Path $distKlasor | Out-Null
$kurulumYolu = Join-Path $distKlasor 'ApexPanel-Kurulum.exe'
Copy-Item -LiteralPath $exeKaynak -Destination $kurulumYolu -Force

$paket = Get-Item -LiteralPath $kurulumYolu
Write-Host ('Kurulum dosyası oluşturuldu (sürüm ' + $surum + '): ' + $kurulumYolu)
Write-Host ('Boyutu: ' + $paket.Length + ' bayt')
