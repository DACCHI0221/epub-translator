# EPUB 번역기

일본어 EPUB을 한국어로 번역하는 Windows 데스크톱 앱입니다. 원문·번역문 병기 출력, 앱 내 읽기, 문장 직접 편집, GitHub 모델 목록 동기화 및 업데이트를 지원합니다.

## 실행 방법

1. `dist/` 폴더의 `실행 파일.bat`을 실행합니다. (`app/epub-translator.exe`가 없으면 최신 릴리즈를 받아옵니다.)
2. `설정` 탭에서 Google AI Studio API 키를 추가하고 `키 확인`을 누릅니다.
3. `번역` 탭에서 EPUB 파일을 고른 뒤 번역을 시작합니다.

## 모델 목록 (`models.json`)

- 기본 활성화 모델은 Flash-Lite 계열(`gemini-3.5-flash-lite`, `gemini-3.1-flash-lite`)입니다.
- `설정` → `GitHub 동기화`를 누르면 기존·커스텀 모델을 지우고 저장소 `models.json` 기준으로 덮어씁니다.

## 빌드

```powershell
cargo test
cargo build --release
```
