<#
.SYNOPSIS
  สร้าง release ของ Quick Touchpad: ทดสอบ → build → ตัวติดตั้ง → SHA256SUMS → เซ็น (minisign) → GitHub release แบบ draft

.DESCRIPTION
  ต้องมี: Rust (toolchain ที่ใช้อยู่), Node 18+, Inno Setup 6 (ISCC.exe), gh (login แล้ว)
  signing key: %USERPROFILE%\.quick-touchpad-signing\update-signing.key (สร้างด้วย tools/sign — อยู่นอก repo เสมอ)
  release ที่สร้างเป็น **draft** — ตรวจไฟล์แล้วกด Publish เองบน GitHub

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1
  powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -SkipTests -NoGitHub
#>
param(
    [switch]$SkipTests,
    [switch]$NoGitHub,
    [string]$KeyPath = (Join-Path $env:USERPROFILE '.quick-touchpad-signing\update-signing.key')
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Step([string]$name, [scriptblock]$block) {
    Write-Host "==> $name" -ForegroundColor Cyan
    & $block
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) { throw "$name failed (exit $LASTEXITCODE)" }
}

# ---------- เวอร์ชัน ----------
$meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
$ver = ($meta.packages | Where-Object { $_.name -eq 'quick-touchpad' }).version
$tag = "v$ver"
Write-Host "Quick Touchpad $ver" -ForegroundColor Green
if (-not (Select-String -Path CHANGELOG.md -Pattern "^## \[?$([regex]::Escape($ver))\]?" -Quiet)) {
    throw "CHANGELOG.md has no section for $ver"
}

# ---------- เครื่องมือ ----------
$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 (ISCC.exe) not found' }
if (-not (Test-Path $KeyPath)) { throw "signing key not found: $KeyPath" }
if ($KeyPath.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'signing key must live outside the repository'
}

# ---------- ทดสอบ ----------
if (-not $SkipTests) {
    Invoke-Step 'cargo fmt --check' { cargo fmt --check }
    Invoke-Step 'cargo clippy' { cargo clippy --all-targets --locked -- -D warnings }
    Invoke-Step 'cargo test' { cargo test --locked }
    Invoke-Step 'node --test' { node --test tests/js/ }
}

# ---------- signing tool + ตรวจว่า key ตรงกับ public key ที่ฝังใน exe ----------
Invoke-Step 'build qt-sign' { cargo build --release --manifest-path tools/sign/Cargo.toml }
$qtSign = Join-Path $root 'tools\sign\target\release\qt-sign.exe'
$pubFromKey = (& $qtSign pubkey $KeyPath | Select-Object -Last 1).Trim()
$embedded = (Get-Content assets\update-signing.pub | Select-Object -Last 1).Trim()
if ($pubFromKey -ne $embedded) {
    throw 'assets/update-signing.pub does not match the signing key — updates would be rejected'
}

# ---------- build ----------
Invoke-Step 'cargo build --release' { cargo build --release --locked }
$dist = Join-Path $root 'dist'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory $dist | Out-Null
Invoke-Step 'installer' { & $iscc "/DAppVersion=$ver" /Q installer\quick-touchpad.iss }
$setup = "QuickTouchpad-Setup-$ver.exe"
$portable = "quick-touchpad-$ver-portable.exe"
Copy-Item target\release\quick-touchpad.exe (Join-Path $dist $portable)
if (-not (Test-Path (Join-Path $dist $setup))) { throw "missing dist\$setup" }

# ---------- SHA256SUMS + ลายเซ็น ----------
$lines = foreach ($f in @($setup, $portable)) {
    $h = (Get-FileHash (Join-Path $dist $f) -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $f"
}
# LF, ไม่มี BOM — รูปแบบเดียวกับ sha256sum
[IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS'), (($lines -join "`n") + "`n"))
Invoke-Step 'sign SHA256SUMS' { & $qtSign sign $KeyPath (Join-Path $dist 'SHA256SUMS') }

Get-ChildItem $dist | Format-Table Name, @{ n = 'Size (KB)'; e = { [math]::Round($_.Length / 1KB) } } -AutoSize
Get-Content (Join-Path $dist 'SHA256SUMS')

if ($NoGitHub) { return }

# ---------- GitHub release (draft) ----------
$notes = Join-Path $dist 'notes.md'
$changelog = Get-Content CHANGELOG.md -Raw -Encoding UTF8
$m = [regex]::Match($changelog, "(?ms)^## \[?$([regex]::Escape($ver))\]?.*?(?=^## |\z)")
[IO.File]::WriteAllText($notes, $m.Value)
$assets = @($setup, $portable, 'SHA256SUMS', 'SHA256SUMS.minisig') | ForEach-Object { Join-Path $dist $_ }
Invoke-Step 'gh release create (draft)' {
    gh release create $tag @assets --draft --title "Quick Touchpad $ver" --notes-file $notes --verify-tag
}
Write-Host "Draft release $tag created — review it on GitHub, then Publish." -ForegroundColor Green
