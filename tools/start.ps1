# 現場OS 起動スクリプト（Windows）
#   「現場OSを起動.bat」をダブルクリックすると、このスクリプトが実行されます。
#   - Rust / Node.js があれば、必要な分だけビルドしてから起動（2回目以降は数秒）
#   - 無ければ、ビルド済みの genba-os.exe をそのまま起動
#   - 起動するとブラウザが自動で開きます。データは .\data に保存されます。
param([switch]$Shortcut)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$Host.UI.RawUI.WindowTitle = '現場OS'

function Fail($msg) {
    Write-Host ''
    Write-Host "  [エラー] $msg" -ForegroundColor Red
    Write-Host ''
    Read-Host '  Enter キーで閉じます'
    exit 1
}

if ($Shortcut) {
    $desktop = [Environment]::GetFolderPath('Desktop')
    $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $desktop '現場OS.lnk'))
    $lnk.TargetPath = Join-Path $root '現場OSを起動.bat'
    $lnk.WorkingDirectory = $root
    $lnk.IconLocation = "$env:SystemRoot\System32\shell32.dll,13"
    $lnk.Description = '現場OS を起動します'
    $lnk.Save()
    Write-Host '  デスクトップに「現場OS」のショートカットを作成しました。' -ForegroundColor Green
    Start-Sleep -Seconds 2
    exit 0
}

$exeCandidates = @(
    (Join-Path $root 'backend\target\release\genba-os.exe'),
    (Join-Path $root 'genba-os.exe')
)
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
$npm = Get-Command npm -ErrorAction SilentlyContinue

Write-Host ''
Write-Host '  現場OS を準備しています...' -ForegroundColor Cyan

if ($cargo -and (Test-Path (Join-Path $root 'backend\Cargo.toml'))) {
    # 画面（frontend）: ソースが dist より新しい場合だけビルド
    $dist = Join-Path $root 'frontend\dist\index.html'
    $needUi = -not (Test-Path $dist)
    if (-not $needUi) {
        $built = (Get-Item $dist).LastWriteTime
        $newer = Get-ChildItem (Join-Path $root 'frontend') -Recurse -File -Include *.ts, *.tsx, *.css, *.html, package.json |
            Where-Object { $_.FullName -notmatch '\\(node_modules|dist)\\' -and $_.LastWriteTime -gt $built } |
            Select-Object -First 1
        $needUi = [bool]$newer
    }
    if ($needUi) {
        if (-not $npm) {
            if (-not (Test-Path $dist)) { Fail 'Node.js が見つかりません。https://nodejs.org からインストールしてください。' }
            Write-Host '  （Node.js が無いため、画面は前回ビルドしたものを使います）' -ForegroundColor Yellow
        } else {
            Write-Host '  画面をビルドしています...'
            Push-Location (Join-Path $root 'frontend')
            if (-not (Test-Path 'node_modules')) {
                npm ci --no-audit --no-fund
                if ($LASTEXITCODE -ne 0) { Pop-Location; Fail 'npm ci に失敗しました。' }
            }
            npm run build
            if ($LASTEXITCODE -ne 0) { Pop-Location; Fail '画面のビルドに失敗しました。' }
            Pop-Location
        }
    }
    Write-Host '  サーバーをビルドしています（初回のみ数分かかります）...'
    Push-Location (Join-Path $root 'backend')
    cargo build --release --quiet
    if ($LASTEXITCODE -ne 0) { Pop-Location; Fail 'サーバーのビルドに失敗しました。' }
    Pop-Location
}

$exe = $exeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
    Fail 'genba-os.exe が見つかりません。Rust（https://rustup.rs）をインストールするか、ビルド済みの genba-os.exe をこのフォルダに置いてください。'
}

if (-not $env:GENBA_DATA_DIR) { $env:GENBA_DATA_DIR = Join-Path $root 'data' }
& $exe
if ($LASTEXITCODE -ne 0) { Read-Host '  Enter キーで閉じます' }
