@echo off
setlocal
set "LOCALAPPDATA=%LOCALAPPDATA%\SubSearchCandidateData"
start "" "%~dp0Sub Search.exe" --candidate
