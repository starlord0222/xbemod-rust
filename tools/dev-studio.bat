@echo off
cd /d "%~dp0.."
cargo run -p dev-studio
if errorlevel 1 pause