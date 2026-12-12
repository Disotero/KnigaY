@echo off
cd /d "C:\Users\Теймур\Desktop\myshelf\KnigaY"
del _commit5.bat _commit6.bat 2>nul
git add -A
git commit -m "feat: complete project fixes"
echo Done
