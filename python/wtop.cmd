@echo off
rem Launcher for wtop. Creates a local venv with psutil on first run.
setlocal
set "HERE=%~dp0"
if not exist "%HERE%.venv\Scripts\python.exe" (
    echo First run: setting up Python environment...
    python -m venv "%HERE%.venv" || goto :fail
    "%HERE%.venv\Scripts\python.exe" -m pip install -q -r "%HERE%requirements.txt" || goto :fail
)
"%HERE%.venv\Scripts\python.exe" "%HERE%wtop.py" %*
exit /b %errorlevel%

:fail
echo Setup failed. Make sure Python 3.8+ is installed and on PATH.
exit /b 1
