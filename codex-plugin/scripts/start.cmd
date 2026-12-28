@echo off
rem The same as event.cmd, for the start of a session, where it also says what is missing:
rem the plugin records nothing until Odnu itself is installed. Nothing leaves the computer.
rem Every Odnu that runs on Windows knows Codex, and answers here.
setlocal
set "odnu="
for %%d in ("%PATH:;=" "%") do if not defined odnu if exist "%%~d\odnu.exe" set "odnu=%%~d\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.local\bin\odnu.exe" set "odnu=%USERPROFILE%\.local\bin\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.cargo\bin\odnu.exe" set "odnu=%USERPROFILE%\.cargo\bin\odnu.exe"
if defined odnu (
  "%odnu%" hook codex 2>nul
) else (
  echo {"systemMessage": "Odnu records nothing here yet: the plugin needs the odnu program, for macOS, Linux and Windows. Install it: https://odnu.dev/docs/install.html"}
)
exit /b 0
