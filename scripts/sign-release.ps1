#requires -Version 5.1

<#

Подпись release-бинарей Diskorust (Authenticode, SHA-256 + timestamp).



Сертификат не хранится в репозитории. Варианты:

  * PFX-файл:       $env:DISKORUST_SIGN_PFX = "C:\certs\diskorust.pfx"

                    $env:DISKORUST_SIGN_PFX_PASSWORD = "..."   (или пусто, если без пароля)

  * сертификат в хранилище CurrentUser\My:

                    $env:DISKORUST_SIGN_THUMBPRINT = "0123456789ABCDEF..."

  * путь к signtool: $env:DISKORUST_SIGNTOOL (иначе ищется в Windows Kits).



Запуск: powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-release.ps1

Проверка окружения без подписи: ... -CheckOnly

#>

[CmdletBinding()]

param(

    [string[]]$Files = @(),

    [string]$PfxPath = $env:DISKORUST_SIGN_PFX,

    [string]$PfxPassword = $env:DISKORUST_SIGN_PFX_PASSWORD,

    [string]$Thumbprint = $env:DISKORUST_SIGN_THUMBPRINT,

    [string]$TimestampUrl = "http://timestamp.digicert.com",

    [switch]$CheckOnly

)



$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot



function Find-SignTool {

    if ($env:DISKORUST_SIGNTOOL -and (Test-Path -LiteralPath $env:DISKORUST_SIGNTOOL)) {

        return $env:DISKORUST_SIGNTOOL

    }

    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue

    if ($cmd) { return $cmd.Source }

    $kitsRoot = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"

    if (Test-Path -LiteralPath $kitsRoot) {

        $kits = Get-ChildItem -LiteralPath $kitsRoot -Directory -ErrorAction SilentlyContinue |

            Sort-Object Name -Descending

        foreach ($k in $kits) {

            $candidate = Join-Path $k.FullName "x64\signtool.exe"

            if (Test-Path -LiteralPath $candidate) { return $candidate }

        }

    }

    $appCert = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\App Certification Kit\signtool.exe"

    if (Test-Path -LiteralPath $appCert) { return $appCert }

    return $null

}



$signTool = Find-SignTool

if (-not $signTool) {

    Write-Error "signtool.exe не найден — установите Windows SDK (Signing Tools)"

    exit 2

}



if (-not $Files -or $Files.Count -eq 0) {

    $Files = @("diskorust.exe", "diskorust-mcp.exe", "diskorust-cli.exe") |

        ForEach-Object { Join-Path (Join-Path $RepoRoot "target\release") $_ }

}



$hasPfx = -not [string]::IsNullOrWhiteSpace($PfxPath)

$hasThumb = -not [string]::IsNullOrWhiteSpace($Thumbprint)



if ($CheckOnly) {

    Write-Host "signtool: $signTool"

    if ($hasPfx) { Write-Host "PFX: DISKORUST_SIGN_PFX задан" }

    else { Write-Host "PFX: не задан (DISKORUST_SIGN_PFX)" }

    if ($hasThumb) { Write-Host "Thumbprint: задан" }

    else { Write-Host "Thumbprint: не задан (DISKORUST_SIGN_THUMBPRINT)" }

    exit 0

}



if (-not $hasPfx -and -not $hasThumb) {

    Write-Error "Не задан сертификат: установите DISKORUST_SIGN_PFX (и DISKORUST_SIGN_PFX_PASSWORD) или DISKORUST_SIGN_THUMBPRINT"

    exit 2

}

if ($hasPfx -and -not (Test-Path -LiteralPath $PfxPath)) {

    Write-Error "Файл сертификата не найден: $PfxPath"

    exit 2

}



foreach ($f in $Files) {

    if (-not (Test-Path -LiteralPath $f)) {

        Write-Error "Файл не найден: $f (сначала: cargo build --release -p yd-app -p yd-cli -p yd-mcp)"

        exit 2

    }

}



foreach ($f in $Files) {

    $signArgs = @("sign", "/fd", "SHA256", "/tr", $TimestampUrl, "/td", "SHA256")

    if ($hasPfx) {

        $signArgs += @("/f", $PfxPath)

        if ($PfxPassword) { $signArgs += @("/p", $PfxPassword) }

    } else {

        $signArgs += @("/sha1", $Thumbprint)

    }

    $signArgs += $f

    & $signTool @signArgs

    if ($LASTEXITCODE -ne 0) {

        Write-Error "signtool завершился с кодом ${LASTEXITCODE}: $f"

        exit $LASTEXITCODE

    }

    $sig = Get-AuthenticodeSignature -LiteralPath $f

    if ($sig.Status -ne "Valid") {

        Write-Error "Подпись недействительна ($($sig.Status)): $f"

        exit 1

    }

    Write-Host "Подписан: $f"

}

