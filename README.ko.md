<h1 align="center">pgx2</h1>

<p align="center">
  외부 의존성 없는 순수 Rust 클린룸 IWA(<code>.pages</code>) 문서 엔진과 WebAssembly 브라우저 SDK입니다.
</p>

<p align="center">
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml"><img alt="Security" src="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/releases"><img alt="Release" src="https://img.shields.io/github/v/release/AquilaXk/pgx2?include_prereleases&style=flat-square"></a>
  <a href="https://www.npmjs.com/package/@aquilaxk/pgx2-wasm"><img alt="npm" src="https://img.shields.io/npm/v/%40aquilaxk%2Fpgx2-wasm?style=flat-square&logo=npm"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square"></a>
  <a href="https://github.com/sponsors/AquilaXk"><img alt="GitHub Sponsors" src="https://img.shields.io/github/sponsors/AquilaXk?style=flat-square&logo=githubsponsors&label=Sponsors"></a>
</p>

<p align="center">
  <a href="#빠른-시작"><b>빠른 시작</b></a> ·
  <a href="#npm-및-webassembly-sdk"><b>npm SDK</b></a> ·
  <a href="#아키텍처"><b>아키텍처</b></a> ·
  <a href="#개발"><b>개발</b></a> ·
  <a href="README.md">English</a> | 한국어
</p>

`pgx2`(`v1.0.0`, ABI `0x0100_0000`)는 **27개 크레이트**로 구성한 순수 Rust 헤드리스 IWA(`.pages` / `.template`) 문서 엔진과 `wasm32-unknown-unknown` 브라우저 SDK(`@aquilaxk/pgx2-wasm`)입니다. 모든 크레이트는 외부 의존성과 `unsafe` 블록 없이 Rust `std`만으로 빌드됩니다.

## 주요 기능

- **외부 의존성 없음(`Zero-3P`).** 27개 워크스페이스 크레이트 전체에서 `Cargo.toml`과 `Cargo.lock`에 외부 크레이트가 `0`개이며(MSRV `1.88`), `@aquilaxk/pgx2-wasm` 런타임 npm 의존성도 `0`개입니다.
- **메모리와 스레드 안전성.** 27개 크레이트 전체에서 `unsafe` 블록과 `unsafe fn`이 `0`개입니다(순수 Rust 26개 크레이트에 `#![forbid(unsafe_code)]`, `pgx2-wasm`에 `#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]` 및 `Mutex` 기반 안전한 스테이징). `Rc`/`RefCell` `0`개, 프로덕션 `.unwrap()`/`.expect()`/`todo!()` `0`개, `27/27` `#[non_exhaustive]` `std::error::Error` 타입을 유지합니다.
- **스키마 없는 와이어 무손실 보존.** `.proto` 코드 생성을 쓰지 않습니다. Protocol Buffers v2 와이어 보존(`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`)으로 알 수 없거나 이후 버전에 추가된 IWA 필드를 저장 시 그대로 유지합니다.
- **헤드리스 레이아웃, 타이포그래피, 내보내기.** TrueType/TTC/OpenType 폰트 로딩(`fvar`/`avar`/`gvar`/`hvar` 가변 폰트, `GSUB`/`GPOS`/BiDi 셰이핑, `COLR`/`CPAL`/`sbix` 컬러 이모지), 워드프로세싱·페이지 레이아웃 이중 페이지네이션, `64x64` 타일 4x4 POPCNT 서브픽셀 래스터라이저, `/FontFile2` 서브셋을 포함한 PDF 1.7 출력, OOXML `.docx`·HTML5/MathML·EPUB 3.3 변환을 지원합니다.
- **WebAssembly SDK와 호스트 임베드 계약.** `@aquilaxk/pgx2-wasm`은 `wasm32-unknown-unknown` `cdylib`(함수 익스포트 `33`개, 임포트 `0`개, 문서 상한 `64 MiB`)와 제로카피 Canvas2D, `WebGpuPageRenderer`(WGSL + Canvas2D 폴백), `PGXW` 바이너리 명령 스트림, React/Vue 3/웹 컴포넌트 어댑터, `19/19` 호스트 셸 `MessagePort` RPC, `host-fonts-v1`을 제공합니다.
- **신뢰할 수 없는 입력은 Fail-Closed로 거부합니다.** `SecurityBudget`이 ZIP 엔트리 수, 압축 해제 팽창 비율, Snappy 압축 해제 크기, 와이어 중첩 깊이, 이미지 크기, 전송 페이로드 상한을 강제합니다. `.iwpv2` 복호화는 PBKDF2-HMAC-SHA1, AES-128-CBC, 상수 시간 HMAC-SHA1 검증을 씁니다.
- **검증된 픽셀 일치도와 핫패스 성능.** 네이티브 CLI PNG와 브라우저 WASM RGBA8 사이 `100.000%` `0-LSB` 픽셀 일치, 20개 참조 미리보기 코퍼스 평균 SSIM8 `0.7805`, 지연 JPEG 헤더 검사 `10,402x` 및 4x4 POPCNT 서브픽셀 래스터라이저 `2,639x` 가속을 달성했습니다.

## 빠른 시작

필요한 환경은 네이티브 빌드용 Rust `1.88` 이상과 WebAssembly 패키지·브라우저 스튜디오용 Node.js `24` 이상입니다.

### Rust CLI

```bash
git clone https://github.com/AquilaXk/pgx2.git
cd pgx2
cargo build --release --locked -p pgx2-cli

# 검사, 렌더링, PDF 내보내기, 내장 참조 미리보기 비교, 복호화, 쿼리 플랜 확인
./target/release/pgx2-cli inspect fixtures/samples/formatting.pages
./target/release/pgx2-cli render fixtures/samples/formatting.pages /tmp/formatting_p1.png --dpi 96
./target/release/pgx2-cli pdf fixtures/samples/emoji.pages /tmp/emoji.pdf
./target/release/pgx2-cli diff fixtures/samples/sample-content.pages --dpi 96
./target/release/pgx2-cli decrypt fixtures/samples/native_pages/native_encrypted_pwd.pages /tmp/dec.pages pgx2-fixture-pass
./target/release/pgx2-cli explain-query fixtures/samples "footnote heading" --goal balanced
```

### Rust 라이브러리

```rust
use pgx2::prelude::*;
use pgx2::{PagesBuilder, RenderOptions};

let mut editor = PagesBuilder::a4_korean()
    .heading1("분기별 아키텍처 보고서")
    .paragraph("한글, English, 이모지 😀를 함께 조판하는 클린룸 Rust 문서 엔진입니다.")
    .build_editor()?;

let png_pages = editor.render_pages_png(&RenderOptions::default().with_dpi(96))?;
let (pdf_bytes, _, _) = editor.export_pdf_bytes(Some("Quarterly Report"))?;
```

### npm 패키지와 브라우저 스튜디오

```bash
npm install @aquilaxk/pgx2-wasm
```

로컬 CSP 안전 브라우저 스튜디오(COOP/COEP 헤더, `default-src 'self'`, 외부 CDN·인라인 스크립트 없음)를 실행합니다.

```bash
npm run dev
```

## npm 및 WebAssembly SDK

[`@aquilaxk/pgx2-wasm`](web/README.md)은 `web/dist/pgx2_wasm.wasm` 위에 타입 선언이 포함된 ESM 진입점, `WebAssembly.Memory` 제로카피 RGBA8 프레임 뷰, `PGXW` 바이너리 벡터 스트림, 프레임워크 어댑터, 호스트 셸 `MessagePort` 브리지를 제공합니다.

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
  Pgx2EmbedBridge,
} from '@aquilaxk/pgx2-wasm';

const mod = await loadPgx2Wasm();
const session = mod.createSession();

try {
  const { pageCount } = session.openBytes(pagesBytes);
  if (pageCount > 0) {
    const frame = session.renderPageRgbaZeroCopy(0, 96);
    const renderer = new WebGpuPageRenderer(canvas);
    await renderer.init();
    renderer.present(frame);
  }

  session.replaceUtf16(0, 0, '검토 완료\n');
  const pdfBytes = session.exportPdf();
  const savedPages = session.exportPages();
} finally {
  session.free();
}
```

서브패스 익스포트는 `@aquilaxk/pgx2-wasm/renderer`, `@aquilaxk/pgx2-wasm/embed/protocol`, `@aquilaxk/pgx2-wasm/embed/host-fonts`, `@aquilaxk/pgx2-wasm/adapters/react`, `@aquilaxk/pgx2-wasm/adapters/vue`, `@aquilaxk/pgx2-wasm/adapters/web-component`, `@aquilaxk/pgx2-wasm/wasm`을 포함합니다. 호스트 임베드 RPC, `host-fonts-v1`, 무결성 검증은 [web/README.md](web/README.md)에 정리되어 있습니다.

## 아키텍처

`pgx2`는 와이어 파싱, 문서 편집, 타이포그래피, 레이아웃, 래스터화, 호스트 바인딩을 27개의 비순환 계층 크레이트로 분리하고 컴파일 시점 `#![forbid(unsafe_code)]`를 강제합니다.

<details>
<summary>저장소 구조</summary>

```text
pgx2/
├── crates/
│   ├── pgx2-contracts/      # SecurityBudget Fail-Closed 상한, Q26Pt/PgMicroPt 고정소수점 좌표, 기능 매니페스트
│   ├── pgx2-snappy/         # SWAR 역참조 복사를 적용한 Snappy 프레이밍(0x00)
│   ├── pgx2-wire/           # 스키마 없는 Protocol Buffers v2 와이어 보존 및 프로젝션
│   ├── pgx2-container/      # 보안 강화 ZIP/번들 입출력
│   ├── pgx2-crypto/         # .iwpv2 PBKDF2-HMAC-SHA1, AES-128-CBC, 상수 시간 HMAC-SHA1
│   ├── pgx2-legacy09/       # 레거시 '09 XML/gzip 문서 브리지
│   ├── pgx2-model/          # IWA 아카이브 문서 모델과 무손실 슬롯 저장소
│   ├── pgx2-edit/           # BitRankUtfIndex, 원자적 Undo/Redo, 변경 내용 추적
│   ├── pgx2-font/           # TTF/TTC/OTF, COLR/CPAL, sbix 이모지, fvar/avar/gvar/hvar 가변 폰트
│   ├── pgx2-shaping/        # GSUB/GPOS/BiDi 텍스트 셰이핑
│   ├── pgx2-image/          # PNG, JPEG, TIFF, GIF, BMP 디코딩 및 지연 헤더 검사
│   ├── pgx2-drawable/       # 도형 24종과 마스크 프리셋 7종
│   ├── pgx2-table/          # IEEE 754-2008 BID128 및 BNC v5 표
│   ├── pgx2-calc/           # 340+ 수식 엔진과 Dirty-DAG 재계산
│   ├── pgx2-chart/          # 14종 2D·이중축 차트 렌더링
│   ├── pgx2-equation/       # TeX/LaTeX/MathML 수식 조판기
│   ├── pgx2-layout/         # 워드프로세싱·페이지 레이아웃 이중 페이지네이션
│   ├── pgx2-raster/         # 64x64 타일 4x4 POPCNT 서브픽셀 래스터라이저(wasm32 호환)
│   ├── pgx2-pdf/            # /FontFile2 서브셋 및 인라인 이모지 XObject 지원 PDF 1.7 내보내기
│   ├── pgx2-query/          # CostBasedQueryPlanner, Bloom256, Block-Max WAND 검색
│   ├── pgx2-interop/        # OOXML .docx/OMML, HTML5/MathML, EPUB 3.3 변환기
│   ├── pgx2-ffi/            # unsafe 없는 세대형 u64 핸들 테이블 C-ABI(pgx2.h)
│   ├── pgx2-wasm/           # wasm32-unknown-unknown cdylib 및 PGXW 바이너리 명령 스트림
│   ├── pgx2-corpus/         # 검증된 블랙박스 코퍼스 실행기
│   ├── pgx2/                # 고수준 퍼사드 크레이트 및 핫패스 벤치마크
│   ├── pgx2-cli/            # inspect, render, pdf, diff, decrypt, verify-cleanroom, bench CLI
│   └── pgx2-conformance/    # 차분 적합성 검증기와 구조화 변이 퍼저
├── web/                     # @aquilaxk/pgx2-wasm npm 패키지, 임베드 RPC, 어댑터, CSP 안전 스튜디오
├── fixtures/samples/        # SHA-256 검증을 통과한 블랙박스 .pages 픽스처 66개와 매니페스트
├── specs/                   # 클린룸 와이어·아키텍처 명세
├── scripts/                 # 시각 일치도 및 회귀 검증 스크립트
└── .github/workflows/       # CI, Security(Trivy + Semgrep), Regression, Release(npm OIDC)
```

</details>

### 27개 크레이트 검증 지표

| 지표 | 실측 검증 값 |
| :--- | :--- |
| 워크스페이스 크레이트 | `27`개 (`Cargo.lock` 외부 크레이트 `0`개, `src/` 파일 최대 `<2,000` LOC, `>2,000` LOC 대형 파일 `0`개) |
| 안전성과 API 위생 | `unsafe` 블록/함수 `0`개, 프로덕션 `.unwrap()`/`.expect()`/`todo!()` `0`개, `pub fn -> Result<_, String>` `0`개, `27/27`(`100%`) `#[non_exhaustive]` `std::error::Error` 타입, 엄격한 `RUSTDOCFLAGS="-D warnings"` 통과 |
| 자동화 테스트 스위트 | Rust 테스트 `600`건(단위·통합·적합성·속성·퍼즈 `599`건 + 문서 테스트 `1`건, 실패 `0`, 무시 `0`) + Node/WASM E2E 테스트 `5`건(실패 `0`, 스킵 `0`, 네이티브 CLI PNG == 브라우저 WASM RGBA8 `100.000%` `0-LSB` 일치 포함) |
| 브라우저 WASM 및 npm 패키지 | `@aquilaxk/pgx2-wasm@1.0.0` (`web/dist/pgx2_wasm.wasm`, 함수 익스포트 `33`개, 임포트 `0`개, 호스트 경로 `0`개, `64 MiB` 상한, 호스트 셸 `19/19` RPC + `host-fonts-v1`, WebGPU + 제로카피 Canvas2D 렌더러, React/Vue/WebComponent 어댑터, `PROVENANCE.json` 24/24 SHA-256 검증, `dev-server.mjs --check` PASS) |
| 검증된 실문서 `.pages` 코퍼스 | SHA-256 매니페스트 항목 `66`건(최상위 `.pages` 픽스처 `23`개 + `native_dir_bundle.pages/` 내부 파일 `43`개) |
| 클린룸·보안·문서 게이트 | `pgx2-cli verify-cleanroom .` (`CLEANROOM_OK`), `pgx2-cli audit-host-readiness` (`HOST_INTEGRATION_AUDIT_OK`), `cargo clippy --workspace --all-targets --locked -- -D warnings` (PASS), `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` (PASS), Trivy + Semgrep + SonarCloud CI |
| 퍼즈 및 속성 테스트 | 무의존 결정적 델타 디버깅 슈링커 + `512`회 구조화 변이 퍼저(`crates/pgx2/tests/proptest_and_fuzz.rs`): 패닉 `0`건 |

<details>
<summary>참조 뷰어 시각 일치도 및 핫패스 벤치마크</summary>

모든 비교 이미지(`[참조 뷰어 | pgx2-raster 실출력 | 4x Diff]`)는 로컬 TrueType/TTC/OpenType 폰트로 `pgx2-raster`가 직접 렌더링하고, `.github/workflows/regression.yml`에서 내장 `preview.jpg`, `QuickLook/Preview.pdf`, `qlmanage` 출력과 비교합니다(강제 회귀 기준: `--min-ssim 0.775 --min-fg-ssim 0.260 --min-ink-iou 0.375 --min-w16 86.8 --min-fg-w16 12.8`).

| 코퍼스 픽스처 분류 | 참조 기준 | SSIM8 (전체) | fgSSIM8 (잉크) | within16 | fg within16 | MAE (RGB) | Ink IoU |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `sample-content.pages` | `preview.jpg` | `0.9975` | `0.5304` | `99.78%` | `23.68%` | `0.27` | `0.6160` |
| 허용 라이선스 업스트림 샘플 A | `preview.jpg` | `0.9922` | `0.4468` | `99.37%` | `8.54%` | `0.62` | `0.4593` |
| `emoji.pages` | `preview.jpg` | `0.9865` | `0.1493` | `99.20%` | `8.54%` | `1.01` | `0.2733` |
| `native_pages/native_korean_typography.pages` | `preview.jpg` | `0.9789` | `0.6585` | `97.84%` | `18.74%` | `1.69` | `0.6145` |
| `native_pages/native_page_layout.pages` | `preview.jpg` | `0.9749` | `0.4469` | `98.21%` | `13.47%` | `2.29` | `0.5411` |
| 허용 라이선스 업스트림 레이아웃 픽스처 | `QuickLook/Preview.pdf` | `0.9442` | `0.5380` | `93.89%` | `23.55%` | `3.30` | `0.7986` |
| `native_pages/native_wp_korean_table_image.pages` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_dir_bundle.pages/` | `preview.jpg` | `0.9032` | `0.5444` | `90.71%` | `30.29%` | `6.38` | `0.7038` |
| `native_pages/native_wp_legacy09.pages` | `qlmanage` | `0.9028` | `0.5199` | `94.08%` | `54.85%` | `5.91` | `0.7188` |
| `formatting.pages` | `preview.jpg` | `0.8204` | `0.0997` | `90.41%` | `5.60%` | `11.54` | `0.2109` |
| `kitchen-sink.pages` | `preview.jpg` | `0.7508` | `0.1220` | `86.70%` | `5.57%` | `15.67` | `0.2339` |
| **20개 픽스처 전체 평균** | 혼합 | **`0.7805`** | **`0.2677`** | **`87.23%`** | **`13.25%`** | **`13.38`** | **`0.3854`** |

순수 Rust 무의존 벤치마크(`cargo bench -p pgx2 --bench pgx2_hotpaths --locked`, `pgx2-cli bench`):

| 서브시스템 벤치마크 | 기준선 | 최적화 후 | 측정 속도 향상 / 이득 |
| :--- | :---: | :---: | :---: |
| 4x4 POPCNT 서브픽셀 래스터라이저 (`512p`) | `645,575.7 us` | `244.6 us` | **`2,639.48x`** |
| 지연 JPEG 헤더 검사 (실 JPEG `18`개) | `72,817 us` | `7 us` | **`10,402.4x`** |
| 표 병합 비트셋 슬라이서 (`512`행, 병합 `48`건) | `21,444.8 us` | `47.8 us` | **`448.71x`** |
| 수식 엔진 Dirty-DAG 재계산 (`1,026`개 수식) | `2,530.1 us` | `14.7 us` | **`172.02x`** |
| 키 입력 CoW 제자리 고속 패치 (`180`개 문단) | `1,076 us` | `61 us` | **`17.64x`** |
| BNC v5 POPCNT 열 프로젝션 (`4,096`행) | `1,855.4 us` | `144.9 us` | **`12.81x`** |
| 와이어 비트마스크 프로젝션 (`366 KB` 페이로드) | `12 us` | `< 1 us` | **`12.00x`** |
| `BitRankUtfIndex` (`304 KB` UTF-8/16) | `282 us` (`7.30 MB`) | `95 us` (`114 KB`) | **`2.97x` 속도, RAM `64.0x` 절감** |
| `Bloom256` 배치-64 비트 필터 (`64K` 문서) | `46 us` | `14 us` | **`3.29x`** |
| 비용 기반 쿼리 최적화기 (`CostModel`) | `2 us` (전체 스캔) | `1 us` (`BlockMaxWandTopK`) | **`2.00x`**, RAM `38%` 절감 |
| FFI 세대형 핸들 아레나 조회 | `748 us` | `167 us` | **`4.48x`** |
| Snappy SWAR 압축 해제 (`128 KiB` / `304 KiB`) | — | `24.3 us` / `30 us` | **`~5.4-10.1 GB/s`** |

</details>

## 개발

```bash
# 포맷, 엄격한 Clippy, 엄격한 Rustdoc, 전체 테스트, 핫패스 벤치마크
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cargo bench -p pgx2 --bench pgx2_hotpaths --locked

# 클린룸 구조 감사와 호스트 연동 준비 감사
./target/release/pgx2-cli verify-cleanroom .
./target/release/pgx2-cli audit-host-readiness

# 브라우저 WASM 빌드, 무결성 검증, E2E + 0-LSB 일치 테스트, 스튜디오 점검, 패키지 검증
npm run build
npm run verify:provenance
npm test
node web/dev-server.mjs --check
npm run pack:check
```

- **클린룸과 무결성 게이트.** `pgx2-cli verify-cleanroom .`은 워크스페이스 전체에서 `.proto` 파일 `0`개, `unsafe` 블록 `0`개, 외부 크레이트 `0`개, 픽스처 SHA-256 무결성을 검사합니다. `npm run verify:provenance`는 호스트 경로가 없는 `web/PROVENANCE.json`을 Fail-Closed로 검증합니다. 자세한 내용은 [PROVENANCE.md](PROVENANCE.md)와 [CONTRIBUTING.md](CONTRIBUTING.md)를 참고하십시오.
- **정적 분석과 보안 스캔.** CI에서 SonarCloud(`sonar-project.properties`, LCOV 커버리지 포함), Trivy 파일시스템 취약점·시크릿·설정 오류 스캔(`trivy.yaml`), Semgrep SAST(`p/rust`, `p/javascript`, `p/typescript`, `p/security-audit`, `p/secrets`)를 `.github/workflows/security.yml`로 실행합니다.
- **릴리스와 npm OIDC 배포.** `v*` 태그를 푸시하면 `.github/workflows/release.yml`이 네이티브 바이너리, WASM 번들, CycloneDX 1.5 SBOM, `SHA256SUMS.txt`, GitHub Release 에셋을 만들고, OIDC Trusted Publishing과 Sigstore provenance로 `@aquilaxk/pgx2-wasm`을 npm에 배포합니다. 변경 이력은 [CHANGELOG.md](CHANGELOG.md)에 있습니다.

## 피드백

버그나 렌더링 차이를 발견했다면 [이슈](https://github.com/AquilaXk/pgx2/issues/new)를 남겨 주세요. 질문, 아이디어, 연동 사례는 [Discussions](https://github.com/AquilaXk/pgx2/discussions)에 올려 주세요. `pgx2`가 도움이 되었다면 스타를 눌러 주세요. 다른 사람도 프로젝트를 쉽게 찾을 수 있습니다.

## 후원

`pgx2`는 무료 오픈소스입니다. 후원금은 클린룸 엔진 개발과 CI 유지 보수에 쓰입니다. 후원은 [github.com/sponsors/AquilaXk](https://github.com/sponsors/AquilaXk)에서 할 수 있습니다.

### 후원자

여러분의 이름을 기다립니다. [후원하기](https://github.com/sponsors/AquilaXk)

## 보안

취약점은 [SECURITY.md](SECURITY.md)에 적힌 방법으로 비공개 제보해 주십시오. 공개 이슈로 올리지 마십시오.

## 라이선스

`pgx2`는 [MIT License](LICENSE)로 배포합니다.

- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): 블랙박스 적합성 픽스처 출처, 업스트림 라이선스 조건, 런타임 폰트 탐색 안내입니다.
- [fixtures/samples/MANIFEST.sha256.tsv](fixtures/samples/MANIFEST.sha256.tsv): 모든 코퍼스 픽스처의 SHA-256 검증 매니페스트입니다.
