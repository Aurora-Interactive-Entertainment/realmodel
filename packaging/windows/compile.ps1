$ErrorActionPreference = 'Stop'
$manifest = "$PSScriptRoot/../../src-tauri/Cargo.toml"
$target = (cargo metadata --no-deps --format-version 1 --manifest-path $manifest | ConvertFrom-Json).target_directory
if ($LASTEXITCODE -ne 0 -or !$target) { throw '无法确定 Cargo 构建目录' }
$exe = Join-Path $target 'x86_64-pc-windows-msvc/release/realmodel.exe'
$compiler = @("$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe", "$env:ProgramFiles\Inno Setup 7\ISCC.exe",
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source) |
    Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (!$compiler) { throw '需要 Inno Setup 7。请安装 JRSoftware.InnoSetup.7，或将 ISCC.exe 加入 PATH。' }

# 打包时验证微软引导程序的签名。已装运行时的设备可直接离线安装应用。
$out = New-Item -ItemType Directory -Path (Join-Path $target 'installer') -Force
$bootstrap = Join-Path $target 'MicrosoftEdgeWebview2Setup.exe'
if (!(Test-Path -LiteralPath $bootstrap)) {
    $download = "$bootstrap.$([guid]::NewGuid()).tmp.exe"
    try {
        Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $download
        Move-Item -LiteralPath $download -Destination $bootstrap
    } finally {
        if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download }
    }
}
$signature = Get-AuthenticodeSignature -LiteralPath $bootstrap
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.GetNameInfo('SimpleName',$false) -ne 'Microsoft Corporation') {
    throw "WebView2 引导程序签名验证失败，请清理缓存后重试：$bootstrap"
}
& $compiler "/DAppExe=$exe" "/DBootstrap=$bootstrap" "/O$out" "$PSScriptRoot/realmodel.iss"
exit $LASTEXITCODE
