# AGENTS.md

이 문서는 `DACCHI0221/epub-translator` 저장소에서 AI 에이전트가 지켜야 할 개발, 브랜치 분리, 배포 규칙을 정의한다.

## 1. 프로젝트 개요

- Windows용 Rust(`eframe`/`egui`) 일본어→한국어 EPUB 번역 데스크톱 앱 (`DACCHI0221/epub-translator`).
- 주요 경로:
  - `src/ai/`: Gemini 스트리밍 번역 엔진, Rate Limit, 고유명사 추출
  - `src/epub/`: EPUB 파싱, 병기(bilingual) XHTML 생성 및 저장
  - `src/ui/`: `eframe`/`egui` GUI (`app.rs`, `direct_edit.rs`, `theme.rs`, `views/`)
  - `src/models.rs`, `models.json`: 모델 프로파일 및 원격 동기화 데이터
  - `src/updater.rs`: GitHub Releases 자가 업데이트(`v*` 태그) 및 `main/models.json` 동기화
  - `dist/`: 포터블 런처(`실행 파일.bat`), `사용법.txt`, 로컬 테스트 바이너리(`dist/app/epub-translator.exe`, gitignore)
  - `.github/workflows/release.yml`: `v*` 태그 푸시 시 Windows 릴리즈 바이너리·체크섬 자동 배포
  - `.github/workflows/ci.yml`: `dev`/`main` 푸시 및 `main` PR 시 `models.json` 검증 + `cargo test`

## 2. 작성·소통 규칙 (AI Slop 금지)

- 작업 보고, 커밋 메시지, `CHANGELOG.md`, 코드 주석, 문서 전반에서 AI 특유의 장황한 설명, 과장, 호들갑을 금지한다.
- 금지 표현: "혁신적", "대폭 개선", "완벽하게 해결", 불필요한 서론·마무리 멘트, 이모지 남발, 과도한 칭찬·감탄.
- 사실과 변경 내용만 짧고 건조하게 기록한다.
- `CHANGELOG.md`는 기존 `v1.0.1` 형식(`- 모든 모델의 첫 토큰 타임아웃(TTFT)을 10초로 통일.`)처럼 사용자 관점의 담백한 한국어 한 줄 항목으로 유지한다.
- 커밋 메시지는 간결한 영어 Conventional Commits 형식(`feat:`, `fix:`, `refactor:`, `chore:`, `docs:`, `release:`)을 사용한다.

## 3. 브랜치 정책 (`dev` / `main` 자동 분리)

- **일상 작업은 항상 `dev`**: 기능 개발, 버그 수정, 리팩터링, 문서/설정 수정은 무조건 `dev` 브랜치에서만 수행한다.
- **작업 시작 전 자동 점검**:
  1. `git fetch origin`으로 원격 상태를 확인한다.
  2. 현재 브랜치가 `dev`가 아니면 편집 전에 자동으로 `dev`로 전환한다. (`dev`가 로컬에 없으면 `origin/dev` 추적 브랜치 생성, 원격에도 없으면 `main`에서 `git checkout -b dev`로 생성)
  3. `origin/dev`가 앞서 있으면 `git pull --ff-only origin dev`로 동기화한다.
- **`main` 보호**: 사용자의 명시적 요청이나 승인 없이 `main`에 직접 커밋·머지·푸시하거나 `v*` 태그를 생성하지 않는다.

## 4. 일상 작업 완료 절차 (`dev`)

코드 변경을 마친 뒤 아래 순서를 자동으로 끝까지 수행한다. (문서/워크플로우 등 Rust 빌드와 무관한 변경은 1~3단계를 생략할 수 있다.)

1. `cargo test` 실행 및 전체 통과 확인.
2. `cargo build --release` 실행.
3. 빌드된 `epub-translator.exe`를 `dist/app/epub-translator.exe`로 복사해 사용자가 `dist/실행 파일.bat`로 바로 테스트할 수 있게 갱신.
   - `.cargo/config.toml`에 `target-dir`가 저장소 외부로 지정되어 있을 수 있으므로 `target/release`를 하드코딩하지 말고, `(cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory` 아래 `release\epub-translator.exe`를 복사한다.
   - 기존 앱이 실행 중이어서 파일이 잠겨 있으면 강제 종료하지 말고 사용자에게 종료 후 재시도를 안내한다.
4. `git status`로 커밋 대상 확인(민감/개인/대용량 파일 혼입 방지).
5. `dev`에 간결한 영어 Conventional 커밋 메시지로 커밋.
6. `git push origin dev` 실행.
7. **배포 여부 질문(필수)**: 작업 보고 끝에 항상 짧게 `main` 배포 여부를 묻는다. 이때 변경 성격에 맞는 권장 SemVer 버전(`vX.Y.Z`)과 `CHANGELOG.md` 한 줄 초안을 함께 제시한다. (과장·군더더기 없이 2~3줄 이내)

## 5. 릴리즈 배포 절차 (`dev` → `main` + `v*` 태그)

사용자가 배포를 승인하거나 명시적으로 릴리즈를 요청할 때만 수행한다.

- **SemVer 기준**:
  - `patch` (`vX.Y.Z+1`): 버그 수정, 타임아웃·파라미터 조정, 소폭 개선
  - `minor` (`vX.Y+1.0`): 새 기능 추가, 주요 동작 확장
  - `major` (`vX+1.0.0`): 호환성이 깨지는 변경 또는 대규모 개편
- **실행 순서**:
  1. 버전 번호와 `CHANGELOG.md` 문구가 아직 확정되지 않았으면 짧게 제안해 승인을 받는다.
  2. `dev` 브랜치에서 `Cargo.toml`의 `version`을 `X.Y.Z`로 갱신하고 `CHANGELOG.md` 최상단에 `## vX.Y.Z` 항목을 추가한다.
     - `APP_VERSION`은 `Cargo.toml`에서, 앱 내 업데이트 로그는 `include_str!("../CHANGELOG.md")`로 컴파일 시 포함되므로 반드시 태그 전에 반영한다.
  3. `cargo test` 및 `cargo build --release` 실행(`Cargo.lock` 버전 동기화 포함) 후 `dist/app/epub-translator.exe` 갱신.
  4. `dev`에 `release: vX.Y.Z` 커밋 후 `git push origin dev`.
  5. `git checkout main` → `git pull --ff-only origin main` → `git merge --no-ff dev -m "Merge dev for vX.Y.Z"` → `git tag vX.Y.Z` → `git push origin main vX.Y.Z`.
     - `v*` 태그 푸시 시 `.github/workflows/release.yml`이 자동 실행되어 GitHub Release와 `epub-translator.exe`, `checksums.txt`, `실행 파일.bat`, `사용법.txt`를 배포한다.
  6. **즉시 `git checkout dev`로 복귀**한다.
  7. 완료 사실을 간결하게 보고한다. (머지·태그 푸시 완료 및 GitHub Actions 릴리즈 빌드 시작됨)

## 6. 예외 절차: `models.json` 업데이트

- 앱의 `GitHub 동기화`는 `https://raw.githubusercontent.com/DACCHI0221/epub-translator/main/models.json`을 직접 읽는다.
- `models.json` 변경 시 `src/models.rs`의 `default_model_profiles()`도 함께 동기화하고 `cargo test` 통과 후 `dev`에 커밋·푸시한다.
- 이후 사용자에게 아래 두 가지 중 선택을 묻는다:
  - 태그 없이 `models.json`만 `main`에 즉시 동기화(exe 재배포 없이 `GitHub 동기화` 즉시 반영)
  - 다음 정식 `v*` 릴리즈에 묶어 배포
- `models.json`만 즉시 동기화 승인 시:
  - `git checkout main` → `git pull --ff-only origin main` → `git checkout dev -- models.json` → `git commit -m "chore: sync models.json"` → `git push origin main` (태그 생성 금지) → `git checkout dev` 복귀.

## 7. 커밋 보호 및 환경 주의사항

- 절대 커밋 금지: `*.epub`, `dist/app/*.exe`, `dist/app/*.new.exe`, `dist/app/*.bak`, `epub_translation_config.json`(API 키 포함), `sessions/`, `logs/`, `.cargo/config.toml`, `*.log`, `*.tmp`, `*.part`.
- `dist/실행 파일.bat`은 `.gitattributes`에 따라 CRLF + UTF-8(BOM 없음) 유지.
- `gh` CLI가 없을 수 있으므로 Git 배포/브랜치 흐름은 표준 `git` 명령만으로 완결한다.
- Windows PowerShell 5.1 환경에서는 `&&` 대신 `;`과 `$LASTEXITCODE` 확인을 사용한다.
