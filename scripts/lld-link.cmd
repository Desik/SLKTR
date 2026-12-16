@echo off
setlocal
if defined SLKTR_RUST_LLD goto :have_env_lld
for /f "usebackq delims=" %%i in (`rustc --print sysroot`) do set "SYSROOT=%%i"
set "LLD=%SYSROOT%\lib\rustlib\x86_64-pc-windows-msvc\bin\rust-lld.exe"
if not exist "%LLD%" (
  echo lld-link wrapper: rust-lld not found at "%LLD%"; ensure rustc is on PATH. 1>&2
  exit /b 1
)
goto :run
:have_env_lld
set "LLD=%SLKTR_RUST_LLD%"
:run
set "ARG1=%~1"
if /i "%ARG1:~0,1%"=="@" if /i "%~nx1"=="link_args.json" goto :fix_dx_rsp
if /i "%ARG1%"=="-flavor" (
  "%LLD%" %*
) else (
  "%LLD%" -flavor link %*
)
exit /b %ERRORLEVEL%

:fix_dx_rsp
rem Dioxus CLI 0.7.10 proxies rustc linker args via an unquoted newline-separated response
rem file, which breaks paths containing spaces. Re-quote those lines, then link normally.
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0lld-link-rsp.ps1" -Lld "%LLD%" -ResponseFile "%~1"
exit /b %ERRORLEVEL%
