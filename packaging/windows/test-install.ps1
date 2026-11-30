$ErrorActionPreference = 'Stop'
# 在独立目录验收真实安装、覆盖安装、静默卸载。已有产品安装时退出，避免改动用户环境。
$id = 'com.realmodel.verifier_is1'
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
if (Test-Path -LiteralPath $key) { throw '当前用户已安装 RealModel，请在干净的 Windows 测试账户执行验收。' }
$target = (cargo metadata --no-deps --format-version 1 --manifest-path "$PSScriptRoot/../../src-tauri/Cargo.toml" | ConvertFrom-Json).target_directory
$version = (Get-Content -LiteralPath "$PSScriptRoot/../../src-tauri/tauri.conf.json" -Raw -Encoding UTF8 | ConvertFrom-Json).version
$setup = Join-Path $target "installer/RealModel-$version-windows-x64.exe"
$payload = Join-Path $target 'x86_64-pc-windows-msvc/release/realmodel.exe'
$sandbox = Join-Path ([IO.Path]::GetTempPath()) ("RealModel-test-" + [Guid]::NewGuid())
$uninstall = Join-Path $sandbox 'unins000.exe'
python "$PSScriptRoot/test-window.py" $setup
if ($LASTEXITCODE -ne 0) { throw '安装窗体交互验收失败' }
function Run([string]$exe, [string]$arguments) {
    $p = Start-Process -FilePath $exe -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$exe 退出码 $($p.ExitCode)" }
}
try {
    foreach ($pass in 1,2) {
        Run $setup "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOICONS /DIR=`"$sandbox`""
        if ((Get-FileHash (Join-Path $sandbox 'realmodel.exe')).Hash -ne (Get-FileHash $payload).Hash -or
            (Get-ItemProperty -LiteralPath $key).DisplayVersion -ne $version) { throw "第 $pass 次安装的载荷或版本错误" }
    }
} finally {
    if (Test-Path -LiteralPath $uninstall) { Run $uninstall '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' }
}
if ((Test-Path -LiteralPath $sandbox) -or (Test-Path -LiteralPath $key)) { throw '卸载后仍有测试安装残留' }
Write-Host '安装、覆盖安装及卸载通过。'
