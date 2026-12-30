# Compila o programa e o instalador e junta os arquivos da versão em "lancamento". Precisa do Rust e do llvm-mingw no PATH.
param([ValidatePattern('^lancamento[\w.-]*$')][string]$Pasta = 'lancamento')
$raiz = $PSScriptRoot
# tira do programa os caminhos das pastas deste computador
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$raiz=multitrack") -join [char]0x1f
$sai = Join-Path $raiz $Pasta
if (Test-Path -LiteralPath $sai) { Remove-Item -LiteralPath $sai -Recurse -Force }
New-Item -ItemType Directory -Force $sai | Out-Null
foreach ($p in 'app', 'instalador') {
    Push-Location (Join-Path $raiz $p)
    try { cargo build --release --locked; if ($LASTEXITCODE) { exit 1 } } finally { Pop-Location }
}
Copy-Item "$raiz\app\target\release\multitrack.exe" "$sai\Multitrack.exe" -Force
Copy-Item "$raiz\instalador\target\release\instalador.exe" "$sai\Instalar-Multitrack.exe" -Force
Copy-Item "$raiz\instalador\target\release\instalador.exe" "$sai\Desinstalar-Multitrack.exe" -Force
$lock = [IO.File]::ReadAllText("$raiz\app\Cargo.lock")
$ver = [regex]::Match($lock, 'name = "webview2-com-sys"\r?\nversion = "([^"]+)"').Groups[1].Value
if (-not $ver) { throw "Versao de webview2-com-sys nao encontrada em app\Cargo.lock" }
$dll = Get-ChildItem "$env:USERPROFILE\.cargo\registry\src\*\webview2-com-sys-$ver\x64\WebView2Loader.dll" -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $dll) { throw "WebView2Loader.dll nao encontrada para webview2-com-sys $ver" }
Copy-Item $dll.FullName "$sai\WebView2Loader.dll" -Force
$linhas = foreach ($a in 'Multitrack.exe', 'WebView2Loader.dll', 'Instalar-Multitrack.exe', 'Desinstalar-Multitrack.exe') { (Get-FileHash "$sai\$a" -Algorithm SHA256).Hash.ToLower() + "  $a" }
[IO.File]::WriteAllText("$sai\SHA256SUMS.txt", ($linhas -join "`n") + "`n")
