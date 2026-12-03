@echo off
chcp 65001 >nul
setlocal EnableExtensions
title EPUB Translator

cd /d "%~dp0"
set "APP_DIR=%~dp0app"
set "EXE_PATH=%APP_DIR%\epub-translator.exe"
set "NEW_EXE=%APP_DIR%\epub-translator.new.exe"
set "BAK_EXE=%APP_DIR%\epub-translator.exe.bak"
set "EPUB_TRANSLATOR_LAUNCHER=1"

if /i "%~1"=="--apply-update" (
    timeout /t 2 /nobreak >nul
    call :apply_update
    shift
)

:ensure_binary
if exist "%EXE_PATH%" goto :launch_app

echo.
echo [EPUB 번역기] 실행 파일이 없어 최신 릴리즈를 다운로드합니다...
if not exist "%APP_DIR%" mkdir "%APP_DIR%"

powershell -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; $hdr=@{'User-Agent'='epub-translator-bat'}; $rel=$null; try { $rel = Invoke-RestMethod -Headers $hdr 'https://api.github.com/repos/DACCHI0221/epub-translator/releases/latest' } catch {}; if (-not $rel -or -not $rel.assets) { $rels = Invoke-RestMethod -Headers $hdr 'https://api.github.com/repos/DACCHI0221/epub-translator/releases'; $rel = $rels | Where-Object { -not $_.draft } | Select-Object -First 1 }; if (-not $rel) { throw 'No GitHub release found.' }; $asset = $rel.assets | Where-Object { $_.name -eq 'epub-translator.exe' } | Select-Object -First 1; if (-not $asset) { $asset = $rel.assets | Where-Object { $_.name -like '*.exe' } | Select-Object -First 1 }; if (-not $asset) { throw 'No exe asset found in release.' }; $chk = $rel.assets | Where-Object { $_.name -eq 'checksums.txt' -or $_.name -like '*.sha256' } | Select-Object -First 1; $tmp='%NEW_EXE%'; Invoke-WebRequest -UseBasicParsing -Headers $hdr -Uri $asset.browser_download_url -OutFile $tmp; if ($chk) { $txt = (Invoke-WebRequest -UseBasicParsing -Headers $hdr -Uri $chk.browser_download_url).Content; if ($txt -match '([a-fA-F0-9]{64})') { $exp=$Matches[1].ToLower(); $act=(Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower(); if ($exp -ne $act) { Remove-Item $tmp -Force; throw 'SHA-256 verification failed' } } }; Move-Item -Force $tmp '%EXE_PATH%'"

if errorlevel 1 (
    echo.
    echo [오류] 최신 버전을 다운로드하지 못했습니다. GitHub 릴리즈 배포 상태를 확인해주세요.
    echo.
    pause
    exit /b 1
)

:launch_app
"%EXE_PATH%" %*
set "EXIT_CODE=%ERRORLEVEL%"

if "%EXIT_CODE%"=="42" (
    if exist "%NEW_EXE%" (
        echo.
        echo [업데이트] 새 버전을 적용하는 중입니다...
        timeout /t 1 /nobreak >nul
        call :apply_update
        if errorlevel 1 (
            echo [오류] 업데이트 교체에 실패했습니다. 기존 버전으로 복구합니다.
            pause
        )
        goto :launch_app
    )
)

if not "%EXIT_CODE%"=="0" (
    echo.
    echo [오류] 프로그램이 비정상 종료되었습니다. (종료 코드: %EXIT_CODE%^)
    echo.
    pause
    exit /b %EXIT_CODE%
)

exit /b 0

:apply_update
if not exist "%NEW_EXE%" exit /b 0
if exist "%BAK_EXE%" del /f /q "%BAK_EXE%" >nul 2>&1
if exist "%EXE_PATH%" (
    move /y "%EXE_PATH%" "%BAK_EXE%" >nul 2>&1
    if errorlevel 1 exit /b 1
)
move /y "%NEW_EXE%" "%EXE_PATH%" >nul 2>&1
if errorlevel 1 (
    if exist "%BAK_EXE%" move /y "%BAK_EXE%" "%EXE_PATH%" >nul 2>&1
    exit /b 1
)
if exist "%BAK_EXE%" del /f /q "%BAK_EXE%" >nul 2>&1
echo [업데이트] 새 버전 적용 완료. 다시 실행합니다...
exit /b 0
