@echo off
rem The dedicated multiplayer server for Windows. Keep this file beside
rem victory-mp-server.exe and double-click it. Players join with the
rem launcher's MULTIPLAYER tab: Join, this PC's address, UDP port 47770.
rem Change the port or name below if you like. Type `help` in the window.
title VIctory Together server
cd /d "%~dp0"
victory-mp-server.exe --port 47770 --name "VIctory Together server" --bans "%~dp0bans.txt"
echo.
echo The server stopped.
pause
