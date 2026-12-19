@echo off
rem Builds the trace copy of Cemu (D:\Soft\C++\cemu_trace) with Ninja + MSVC.
rem Usage: xtask\cemu\build.cmd [cemu_trace dir]
setlocal
set CEMU=%~1
if "%CEMU%"=="" set CEMU=D:\Soft\C++\cemu_trace
call "D:\Soft\Visual Studio\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
cd /d "%CEMU%" || exit /b 1
if not exist build\build.ninja (
  cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Release || exit /b 1
)
cmake --build build || exit /b 1
