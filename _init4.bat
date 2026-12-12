@echo off
cd /d "C:\Users\Теймур\Desktop\myshelf\KnigaY"
if exist .git rmdir /s /q .git
git init
git add .
git commit -m 'init: initial project structure'
echo Done
