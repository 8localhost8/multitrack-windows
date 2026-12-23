@echo off
rem Baixa o instalador do repositorio oficial e abre. O codigo dele esta em:
rem https://github.com/8localhost8/multitrack-windows/blob/main/instalar.ps1
title Instalar o Multitrack
set "PS1=%TEMP%\multitrack-instalar.ps1"
"%SystemRoot%\System32\curl.exe" -fsSL -o "%PS1%" https://github.com/8localhost8/multitrack-windows/releases/latest/download/instalar.ps1
if errorlevel 1 (
  echo Nao consegui baixar. Confira a internet e tente de novo.
) else (
  "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%PS1%" %*
  del "%PS1%"
)
echo.
pause
