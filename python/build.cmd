@echo off
rem Builds dist\wtop.exe, a single file that runs without Python installed.
setlocal
set "HERE=%~dp0"
if not exist "%HERE%.venv\Scripts\python.exe" (
    python -m venv "%HERE%.venv" || goto :fail
)
"%HERE%.venv\Scripts\python.exe" -m pip install -q -r "%HERE%requirements.txt" pyinstaller || goto :fail
"%HERE%.venv\Scripts\python.exe" -m PyInstaller --onefile --console --name wtop --clean --noconfirm ^
    --icon "%HERE%..\assets\wtop.ico" ^
    --exclude-module tkinter --exclude-module unittest --exclude-module pydoc ^
    --workpath "%TEMP%\wtop-build" --specpath "%TEMP%\wtop-build" ^
    --distpath "%HERE%dist" "%HERE%wtop.py" || goto :fail
echo.
echo Built %HERE%dist\wtop.exe
exit /b 0

:fail
echo Build failed.
exit /b 1
