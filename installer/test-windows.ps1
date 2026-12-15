# インストーラーの動作確認（CI 用）: 新規 → 起動中の上書き更新 → 起動中のアンインストール（データは残る）
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
$app = "$env:LOCALAPPDATA\Programs\GenbaOS"
$exe = "$app\genba-os.exe"
$lnk = "$([Environment]::GetFolderPath('Programs'))\現場OS.lnk"
$env:GENBA_OPEN_BROWSER = '0'
if (Test-Path $app) { throw "$app がすでにあります（実データを守るため中止）" }

function Assert($ok, $msg) { if (-not $ok) { throw "FAIL: $msg" }; Write-Host "PASS: $msg" }
function Run($file) {
    $p = Start-Process $file '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
    Assert ($p.ExitCode -eq 0) "$(Split-Path -Leaf $file) exit code $($p.ExitCode)"
}
function StartApp {
    $p = Start-Process $exe -WorkingDirectory $app -PassThru
    foreach ($i in 1..30) {
        try { Invoke-RestMethod http://127.0.0.1:8080/api/ready | Out-Null; return $p } catch { Start-Sleep 1 }
    }
    throw 'FAIL: サーバーが起動しません'
}

Run $Setup
Assert (Test-Path $lnk) 'スタートメニューに登録される'
$p = StartApp
Assert (Test-Path "$app\data\control.sqlite3") 'データがインストール先の data に作られる'

Run $Setup
Assert $p.HasExited '更新時に起動中の現場OSが止まる'
Assert (Test-Path "$app\data\secret.key") '更新してもデータが残る'
$p = StartApp

Run "$app\unins000.exe"
foreach ($i in 1..20) { if (Test-Path $exe) { Start-Sleep 1 } }
Assert $p.HasExited 'アンインストール時に起動中の現場OSが止まる'
Assert (-not (Test-Path $exe)) 'プログラムが削除される'
Assert (-not (Test-Path $lnk)) 'ショートカットが削除される'
Assert (Test-Path "$app\data\secret.key") 'サイレントアンインストールではデータが残る'
