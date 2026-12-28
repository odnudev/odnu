@echo off
rem Starts Odnu's own MCP server, `odnu mcp`, on Windows, where Claude Code runs this in
rem place of mcp beside it: the turns Odnu recorded on this computer, as tools Claude can
rem use. It reaches nothing but the Odnu on this computer, and never runs an odnu in the
rem folder Claude Code works in: it looks in PATH's folders alone, as cmd.exe wouldn't.
setlocal
set "odnu="
for %%d in ("%PATH:;=" "%") do if not defined odnu if exist "%%~d\odnu.exe" set "odnu=%%~d\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.local\bin\odnu.exe" set "odnu=%USERPROFILE%\.local\bin\odnu.exe"
if not defined odnu if exist "%USERPROFILE%\.cargo\bin\odnu.exe" set "odnu=%USERPROFILE%\.cargo\bin\odnu.exe"
if not defined odnu (
  echo Odnu isn't installed: https://odnu.dev/docs/install.html 1>&2
  exit /b 1
)
"%odnu%" mcp
