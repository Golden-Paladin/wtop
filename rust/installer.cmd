@echo off
rem Builds dist\wtop.exe and then the installer, dist\wtop-setup-<version>.exe.
rem Needs Inno Setup 6 (https://jrsoftware.org/isinfo.php or: winget install JRSoftware.InnoSetup).
setlocal
set "HERE=%~dp0"
call "%HERE%build.cmd" || goto :fail

set "ISCC="
for %%P in ("%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" "%ProgramFiles%\Inno Setup 6\ISCC.exe" "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe") do (
    if exist %%P set "ISCC=%%~P"
)
if not defined ISCC (
    echo Inno Setup 6 not found. Install it with: winget install JRSoftware.InnoSetup
    goto :fail
)

rem Read the version from Cargo.toml (the first line that starts with "version").
set "VER="
for /f "tokens=2 delims==" %%V in ('findstr /b /c:"version" "%HERE%Cargo.toml"') do if not defined VER set "VER=%%~V"
set "VER=%VER: =%"
set "VER=%VER:"=%"

"%ISCC%" /Q /DAppVersion=%VER% "%HERE%installer\wtop.iss" || goto :fail
echo.
echo Built %HERE%dist\wtop-setup-%VER%.exe
exit /b 0

:fail
echo Installer build failed.
exit /b 1
