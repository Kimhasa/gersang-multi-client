# Installs the app that is in `dist`, starts it, puts it over itself the way an update does, and
# takes it off again. Only for a PC that is thrown away afterwards, as those of GitHub are.
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw '쓰고 버리는 PC에서만 실행하는 시험' }

$name = 'Gersang Multi Client'
$installer = Join-Path $PSScriptRoot '..\dist\Gersang-Multi-Client-setup.exe'
$folder = Join-Path $env:ProgramFiles $name
$program = Join-Path $folder 'gersang-multi-client.exe'
$licence = Join-Path $folder 'LICENSE.txt'
# Where `update.rs` has the installer of a newer version wait.
$waiting = Join-Path $folder 'update.exe'
$places = @(
    $program
    $licence
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$name"
    "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\$name.lnk"
    "$env:PUBLIC\Desktop\$name.lnk"
)

function Wait-Until([string] $what, [scriptblock] $is) {
    $begun = Get-Date
    while (-not (& $is)) {
        if (((Get-Date) - $begun).TotalSeconds -gt 60) { throw "1분 안에 안 됨: $what" }
        Start-Sleep -Milliseconds 100
    }
    Write-Host ('{0,5:n1}초  {1}' -f ((Get-Date) - $begun).TotalSeconds, $what)
}

function Wait-App([string] $what) {
    Wait-Until $what { (Get-Process gersang-multi-client -ErrorAction Ignore).MainWindowTitle -eq $name }
}

function Close-App {
    $app = Get-Process gersang-multi-client
    # Without it there is no word of how the app has ended.
    $null = $app.Handle
    $null = $app.CloseMainWindow()
    Wait-Until '종료' { $app.HasExited }
    if ($app.ExitCode -ne 0) { throw "앱이 $($app.ExitCode)로 종료됨" }
}

$null = Start-Process $installer '/S' -PassThru -Wait
foreach ($place in $places) { if (-not (Test-Path $place)) { throw "설치되지 않음: $place" } }
Write-Host '설치됨'
Start-Process $program
Wait-App '실행'
Close-App

Copy-Item $installer $waiting
Remove-Item $licence
Start-Process $waiting '/P /UPDATE /R'
Wait-App '업데이트 후 다시 실행'
if (-not (Test-Path $licence)) { throw '업데이트가 파일을 바꾸지 않음' }
Wait-Until '사용한 설치 파일 삭제' { -not (Test-Path $waiting) }
Close-App

Start-Process (Join-Path $folder 'uninstall.exe') '/S'
Wait-Until '제거' { -not ((@($folder) + $places) | Where-Object { Test-Path $_ }) }
