# Third-Party Notices

루트 [`LICENSE`](LICENSE)의 MITNC-1.0 (`SPDX-License-Identifier: LicenseRef-MITNC-1.0`)은 본 저장소에서 직접 작성한 소스 코드, 스크립트, 문서에만 적용됩니다. 아래 제3자 구성요소에는 MITNC-1.0이 적용되지 않으며 각 원 저작권 및 라이선스 조건을 따릅니다.

## 1. 내장 폰트 (`assets/fonts/PretendardJP-Regular.ttf`, `PretendardJP-SemiBold.ttf`)

- 출처: [orioncactus/pretendard](https://github.com/orioncactus/pretendard)
- 라이선스: SIL Open Font License 1.1 (`OFL-1.1`). 전문은 [`assets/fonts/LICENSE`](assets/fonts/LICENSE)에 포함되어 있으며 `MITNC-1.0` 적용 대상에서 제외됩니다.

## 2. Rust 의존 크레이트 (`Cargo.toml`, `Cargo.lock`)

각 의존 크레이트는 원 라이선스를 유지하며 `MITNC-1.0`으로 재라이선스되지 않습니다. 주요 비-MIT/Apache-2.0 크레이트는 다음과 같습니다.

- `resvg`, `usvg`, `usvg-parser`, `usvg-tree` (`0.37.0`, https://github.com/RazrFalcon/resvg): `MPL-2.0` (원본 크레이트 소스는 crates.io 및 해당 저장소에서 MPL-2.0 조건으로 제공됨)
- `cssparser` (`0.27.2`), `cssparser-macros` (`0.6.1`, https://github.com/servo/rust-cssparser), `selectors` (`0.22.0`, https://github.com/servo/servo), `dtoa-short` (`0.3.5`, https://github.com/upsuper/dtoa-short), `thin-slice` (`0.1.1`, https://github.com/heycam/thin-slice): `MPL-2.0` (원본 크레이트 소스는 crates.io 및 각 저장소에서 MPL-2.0 조건으로 제공됨)
- `epaint_default_fonts` (`0.31.1`, https://github.com/emilk/egui): `(MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0` (내장 기본 폰트는 각 원 폰트 라이선스 유지)
- `webpki-roots` (`1.0.12`, https://github.com/rustls/webpki-roots): `CDLA-Permissive-2.0`
- 그 외 `Unicode-3.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `BSL-1.0`, `0BSD`, `Unlicense`, `CC0-1.0` 등 허용적 라이선스 크레이트 포함

## 3. UI 아이콘 (`src/ui/theme.rs`)

- 인라인 SVG 아이콘은 [Lucide](https://lucide.dev/) (`ISC License`) 형태를 참고했습니다.
