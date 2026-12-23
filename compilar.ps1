# Compila o programa e junta os arquivos da versão em "lancamento". Precisa do Rust e do llvm-mingw no PATH.
$raiz = $PSScriptRoot
# tira do programa os caminhos das pastas deste computador
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$raiz=multitrack") -join [char]0x1f
$sai = Join-Path $raiz 'lancamento'
New-Item -ItemType Directory -Force $sai | Out-Null
Push-Location (Join-Path $raiz 'app')
try { cargo build --release --locked; if ($LASTEXITCODE) { exit 1 } } finally { Pop-Location }
Copy-Item "$raiz\app\target\release\multitrack.exe" "$sai\Multitrack.exe"
Copy-Item "$raiz\instalar.ps1", "$raiz\Instalar-Multitrack.cmd" $sai
$dll = Get-ChildItem "$env:USERPROFILE\.cargo\registry\src\*\webview2-com-sys-*\x64\WebView2Loader.dll" | Select-Object -Last 1
Copy-Item $dll.FullName "$sai\WebView2Loader.dll"
$linhas = foreach ($a in 'Multitrack.exe', 'WebView2Loader.dll', 'instalar.ps1', 'Instalar-Multitrack.cmd') { (Get-FileHash "$sai\$a" -Algorithm SHA256).Hash.ToLower() + "  $a" }
[IO.File]::WriteAllText("$sai\SHA256SUMS.txt", ($linhas -join "`n") + "`n")
