@echo off
rem Builds dist\wtop.exe: one small, static file that runs on any 64-bit Windows 10/11 PC.
rem Needs Rust (rustup.rs) and the Visual Studio C++ Build Tools.
setlocal
set "HERE=%~dp0"
pushd "%HERE%" || goto :fail
cargo build --release || goto :fail
if not exist "%HERE%dist" mkdir "%HERE%dist"
copy /y "%HERE%target\release\wtop.exe" "%HERE%dist\wtop.exe" >nul || goto :fail
popd
echo.
echo Built %HERE%dist\wtop.exe
exit /b 0

:fail
popd
echo Build failed.
exit /b 1
