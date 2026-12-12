@echo off
chcp 65001 >nul
cd /d "%~dp0"
where node >nul 2>nul
if errorlevel 1 (
  echo Не найден Node.js. Установи Node.js 18 или новее.
  pause
  exit /b 1
)
start "MyShelf Preview" /min cmd /c "node preview-server.mjs"
timeout /t 2 /nobreak >nul
start "" http://127.0.0.1:8765
echo MyShelf запущен в браузере.
echo Чтобы остановить сервер, закрой процесс node.exe или окно MyShelf Preview.
