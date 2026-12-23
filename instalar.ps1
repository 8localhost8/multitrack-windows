# Instala o Multitrack na conta de quem usa, sem senha de administrador.
# Baixa a versão mais nova do GitHub, confere os arquivos e instala o WebView2 da Microsoft se faltar.
# Com -Desinstalar, tira o programa e deixa as músicas em Documentos\Multitrack.
param([switch]$Desinstalar, [string]$Pasta = "$env:LOCALAPPDATA\Programs\Multitrack")
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$repo = 'https://github.com/8localhost8/multitrack-windows'
$arquivos = 'Multitrack.exe', 'WebView2Loader.dll', 'instalar.ps1'
$chave = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Multitrack'
$exe = Join-Path $Pasta 'Multitrack.exe'
$atalhos = 'Programs', 'Desktop' | ForEach-Object { Join-Path ([Environment]::GetFolderPath($_)) 'Multitrack.lnk' }

function Write-Passo($texto) { Write-Host "  > $texto" -ForegroundColor Cyan }

function Test-WebView2 {
    $id = 'Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($c in "HKLM:\SOFTWARE\WOW6432Node\$id", "HKLM:\SOFTWARE\$id", "HKCU:\Software\$id") {
        $v = (Get-ItemProperty $c -ErrorAction SilentlyContinue).pv
        if ($v -and $v -ne '0.0.0.0') { return $true }
    }
    $false
}

function Assert-Fechado {
    if (Get-Process Multitrack -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) { throw 'Feche o Multitrack que está aberto e tente de novo.' }
}

function Install-Multitrack {
    Assert-Fechado
    $tmp = Join-Path $env:TEMP "multitrack-$PID"
    New-Item -ItemType Directory -Force $tmp | Out-Null
    try {
        Write-Passo 'Baixando o Multitrack do GitHub...'
        foreach ($a in $arquivos + 'SHA256SUMS.txt') { Invoke-WebRequest "$repo/releases/latest/download/$a" -OutFile "$tmp\$a" -UseBasicParsing }
        Write-Passo 'Conferindo os arquivos...'
        $somas = Get-Content "$tmp\SHA256SUMS.txt"
        foreach ($a in $arquivos) {
            if ($somas -notcontains ((Get-FileHash "$tmp\$a" -Algorithm SHA256).Hash.ToLower() + "  $a")) { throw "O arquivo $a chegou diferente do original. Nada foi instalado." }
        }
        if (Test-WebView2) { Write-Passo 'WebView2 já está instalado.' }
        else {
            Write-Passo 'Instalando o WebView2 da Microsoft. Pode levar alguns minutos...'
            $w = "$tmp\MicrosoftEdgeWebview2Setup.exe"
            Invoke-WebRequest 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $w -UseBasicParsing
            $s = Get-AuthenticodeSignature $w
            if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') { throw 'O instalador do WebView2 não veio assinado pela Microsoft.' }
            Start-Process $w '/silent /install' -Wait
            if (-not (Test-WebView2)) { throw 'O WebView2 não instalou. Baixe pelo site da Microsoft e tente de novo.' }
        }
        Write-Passo 'Instalando e criando os atalhos...'
        New-Item -ItemType Directory -Force $Pasta | Out-Null
        foreach ($a in $arquivos) { Copy-Item "$tmp\$a" $Pasta -Force }
        $com = New-Object -ComObject WScript.Shell
        foreach ($f in $atalhos) { $l = $com.CreateShortcut($f); $l.TargetPath = $exe; $l.WorkingDirectory = $Pasta; $l.Save() }
        New-Item $chave -Force | Out-Null
        $dados = @{
            DisplayName = 'Multitrack'; DisplayIcon = $exe; Publisher = '8localhost8'; URLInfoAbout = $repo; InstallLocation = $Pasta
            DisplayVersion = (Get-Item $exe).VersionInfo.ProductVersion
            UninstallString = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$Pasta\instalar.ps1`" -Desinstalar -Pasta `"$Pasta`""
        }
        foreach ($d in $dados.Keys) { Set-ItemProperty $chave $d ([string]$dados[$d]) }
    }
    finally { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    Write-Host "`n  Pronto! O Multitrack está no menu Iniciar e na área de trabalho." -ForegroundColor Green
}

function Uninstall-Multitrack {
    Assert-Fechado
    $com = New-Object -ComObject WScript.Shell
    foreach ($f in $atalhos) { if ((Test-Path -LiteralPath $f) -and $com.CreateShortcut($f).TargetPath -eq $exe) { Remove-Item -LiteralPath $f } }
    foreach ($a in $arquivos) { Remove-Item -LiteralPath (Join-Path $Pasta $a) -ErrorAction SilentlyContinue }
    if ((Test-Path -LiteralPath $Pasta) -and -not (Get-ChildItem -LiteralPath $Pasta -Force)) { Remove-Item -LiteralPath $Pasta }
    Remove-Item $chave -Recurse -ErrorAction SilentlyContinue
    Write-Host "`n  Multitrack desinstalado. Suas músicas continuam em Documentos\Multitrack." -ForegroundColor Green
}

Write-Host "`n  MULTITRACK`n" -ForegroundColor White
try { if ($Desinstalar) { Uninstall-Multitrack } else { Install-Multitrack } }
catch { Write-Host "`n  Não deu certo: $($_.Exception.Message)" -ForegroundColor Red; exit 1 }
