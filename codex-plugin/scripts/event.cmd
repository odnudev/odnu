@echo off
rem Hands one of Codex's events, which comes on standard input, to Odnu on this computer.
rem Codex runs this on Windows, through cmd.exe, where it runs event.sh elsewhere. Odnu
rem records the turn. Nothing leaves the computer, and no odnu in the folder Codex works
rem in is run: it looks in PATH's folders alone, as cmd.exe wouldn't.
rem
rem Whatever happens, this ends with 0 and never holds Codex up: an exit code of 2 would
rem block a prompt.
setlocal
set "odnu="
for %%d in ("%PATH:;=" "%") do if not defined odnu if exist "%%~d\odnu.exe" set "odnu=%%~d\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.local\bin\odnu.exe" set "odnu=%USERPROFILE%\.local\bin\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.cargo\bin\odnu.exe" set "odnu=%USERPROFILE%\.cargo\bin\odnu.exe"
if defined odnu "%odnu%" hook codex 2>nul
exit /b 0
