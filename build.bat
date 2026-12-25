@echo off
rem Builds AuraWin (Rust) and its installer. Needs Rust (https://rustup.rs) and the "Desktop development with C++" Build Tools.
cargo build --release -p aurawin
if errorlevel 1 goto failed
rem the installer has the app built into it, so it is built second
cargo build --release -p aurawin-setup
if errorlevel 1 goto failed
if not exist dist mkdir dist
copy /Y target\release\aurawin-setup.exe dist\AuraWinSetup.exe >nul
echo.
echo Done.
echo   dist\AuraWinSetup.exe     the installer (install, update, uninstall) - share this one
echo   target\release\aurawin.exe the app on its own
pause
exit /b 0
:failed
echo.
echo Build failed. Copy the error text and send it back.
pause
exit /b 1
