<p align="center">
  <img src="assets/pgx2-logo.svg" width="80" alt="pgx2">
</p>

<h1 align="center">pgx2</h1>

<p align="center">
  외부 의존성 없는 순수 Rust IWA(<code>.pages</code>) 문서 엔진과 로컬 WebAssembly 브라우저 스튜디오입니다.
</p>

<p align="center">
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/AquilaXk/pgx2/actions/workflows/ci.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml"><img alt="Security" src="https://github.com/AquilaXk/pgx2/actions/workflows/security.yml/badge.svg?branch=main&style=flat-square"></a>
  <a href="https://github.com/AquilaXk/pgx2/releases"><img alt="Release" src="https://img.shields.io/github/v/release/AquilaXk/pgx2?include_prereleases&style=flat-square"></a>
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square"></a>
  <a href="https://github.com/sponsors/AquilaXk"><img alt="GitHub Sponsors" src="https://img.shields.io/github/sponsors/AquilaXk?style=flat-square&logo=githubsponsors&label=Sponsors"></a>
</p>

<p align="center">
  <a href="#빠른-시작"><b>빠른 시작</b></a> ·
  <a href="#api--cli"><b>API &amp; CLI</b></a> ·
  <a href="#벤치마크--시각-정합성"><b>벤치마크</b></a> ·
  <a href="#아키텍처"><b>아키텍처</b></a> ·
  <a href="#문서"><b>문서</b></a> ·
  <a href="README.md">English</a> | <b>한국어</b>
</p>

`pgx2`(`v2.1.1`, `v2.0.0` SemVer 호환, ABI `0x0200_0000`)는 **27개 크레이트**로 구성된 순수 Rust 헤드리스 IWA(`.pages` / `.template`) 문서 엔진과 `wasm32-unknown-unknown` 로컬 브라우저 스튜디오·임베드 브리지(`web/`)입니다. 모든 크레이트는 외부 의존성 없이 Rust `std`만으로 빌드되며 `unsafe` 블록이 `0`개입니다.

## 주요 특징

- **외부 의존성 0개 (`Zero-3P`).** 27개 워크스페이스 크레이트 전체의 `Cargo.toml`·`Cargo.lock`에 서드파티 크레이트가 `0`개(MSRV `1.88`)이며, `web/` 역시 JavaScript 런타임 서드파티 의존성이 `0`개입니다.
- **메모리·스레드 안전성.** 워크스페이스 전체 `unsafe` 블록·`unsafe fn` `0`개(순수 Rust 26개 크레이트 `#![forbid(unsafe_code)]`, `pgx2-wasm` `Mutex` 스테이징), `Rc`/`RefCell` `0`개, 프로덕션 `.unwrap()`/`.expect()`/`todo!()` `0`개, `27/27` `#[non_exhaustive]` `std::error::Error` 타입을 유지합니다.
- **스키마 없는 와이어 무손실 보존.** `.proto` 코드 생성 없이 Protocol Buffers v2 TLV 와이어를 직접 처리(`ComponentSlot::Clean`, `ArchiveObject::untouched_frame`, `RawField::original_wire_bytes`)해 알 수 없는 IWA 필드를 저장 시 그대로 보존합니다.
- **헤드리스 조판·래스터라이저·내보내기.** TrueType/TTC/OpenType 폰트(`fvar`/`avar`/`gvar`/`hvar` 가변 폰트, `GSUB`/`GPOS`/BiDi 셰이핑, `COLR`/`CPAL`/`sbix` 컬러 이모지, SIL OFL 번들 `Carlito` 기준 폰트), 워드프로세서·페이지 레이아웃 이중 모드 페이지네이션, `64x64` 타일 4x4 POPCNT 서브픽셀 래스터라이저, `/FontFile2` 서브셋 기반 결정적 PDF 1.7, OOXML `.docx`·HTML5/MathML·EPUB 3.3 상호운용성을 지원합니다.
- **WebAssembly 스튜디오와 호스트 임베드 계약.** `web/`은 `wasm32-unknown-unknown` `cdylib`(`pgx2_create_sample` 포함 `34`개 함수 export, `0`개 import, `64 MiB` 상한), 제로카피 Canvas2D, `WebGpuPageRenderer`(WGSL + Canvas2D 폴백), `PGXW` 바이너리 커맨드 스트림, React/Vue 3/Web Component 어댑터, `19/19` 호스트 셸 `MessagePort` RPC, `host-fonts-v1`을 제공합니다.
- **비신뢰 입력 Fail-Closed 차단.** `SecurityBudget`이 ZIP 엔트리 수, 압축 팽창 비율, Snappy 해제 크기, 와이어 중첩 깊이, 이미지 크기, 전송 페이로드를 엄격하게 제한하며 모든 공개 비신뢰 진입점에서 `budget.validate()?`를 무조건 강제합니다(`PGX2-B027`). `.iwpv2` 암호화·복호화는 PBKDF2-HMAC-SHA1, AES-128-CBC, 상수 시간 HMAC-SHA1 검증을 사용합니다.
- **교차 타깃 결정성과 내장 프리뷰 시각 유사도의 분리 검증.** **교차 타깃 결정성**: 네이티브 CLI PNG와 브라우저 WASM RGBA8 간 `100.000%` `0-LSB` 픽셀 일치(`npm test` 차이 `0`바이트). **내장 프리뷰 / QuickLook 시각 유사도**(클라우드 CI 실시간 데스크톱 앱 렌더링 `0`건과 구분): 이중선형 리사이즈 없는 고정 DPI 비교와 `39/39` 절대 물리 페이지 크기 검증(`<= 2.0pt`) 기준 **Linux CI 강제 지표**(번들 OFL 폰트 `38`종/`44`비교 페이지 + 미비교 `24/24` 무결성 검증: `FG Exact` `9.05%`, `fgSSIM8` `0.7482`, `Ink IoU` `0.7592`, `SSIM8` `0.9551`)와 **macOS 지표**(OS 폰트 `39`종/`45`비교 페이지 + 미비교 `24/24` 무결성 검증: `FG Exact` `10.21%`, `fgSSIM8` `0.7929`, `Ink IoU` `0.8012`, `SSIM8` `0.9615`, 실제 문서 `42`종 IWA 커버리지 `100.00%`)를 병기·강제하며(`7/7` PDF 멀티페이지 일치 + `30/30` `Properties.plist` 검증, `scripts/compare_real_app_oracle.py`, 단조 기준선 가드 및 [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md)), JPEG 지연 헤더 프로브 `10,402x`, 4x4 POPCNT 서브픽셀 래스터라이저 `2,639x` 가속을 제공합니다.

## 지원 포맷 및 출력

| 포맷 / 출력 | 읽기 | 쓰기 | 렌더링 | 비고 / 표준 |
| :--- | :---: | :---: | :---: | :--- |
| **IWA 아카이브** (`.pages`, `.template`) | 지원 | 지원 | 지원 | 단일 ZIP 및 디렉터리 번들, 무손실 Protobuf v2 TLV 보존, Snappy (`0x00`) 프레이밍 |
| **암호화 `.pages`** (`.iwpv2`) | 지원 | 지원 | 지원 | PBKDF2-HMAC-SHA1, AES-128-CBC, 상수 시간 HMAC-SHA1 검증, 선택적 복호화 |
| **구형 '09** (`.pages` XML/gzip) | 지원 | 지원 | 지원 | `index.xml.gz` SWAR LZ77 gzip·`XmlArena` 파서/라이터 및 IWA 양방향 변환 (`migrate-09` / `export-09`) |
| **PDF 1.7** (`.pdf`) | — | 지원 | 지원 | 바이트 재현 ISO 32000-1 출력, `/FontFile2` TrueType 서브셋, `/ToUnicode` CMap, 링크·목차·`Pdf17Inspector` |
| **PNG / RGBA8 / SVG / `PGXW`** | PNG/JPEG/TIFF/GIF/BMP + HEIC 프리뷰 / PDF 래스터·벡터 | 지원 | 지원 | `64x64` 더티 타일 4x4 POPCNT 래스터라이저, `render-diff` 픽셀/SSIM 게이트, `0-LSB` Native==WASM, `PGXW` 스트림; OS 코덱이 필요한 HEVC/AV1은 구조화 `MediaContainerDiagnostic`·`PagesWriteLoss`로 보고 |
| **OOXML `.docx` & OMML** | 지원 | 지원 | — | WordprocessingML + OMML 수식, 표(`gridSpan`/`vMerge`), 스타일, 하이퍼링크, 각주 양방향 변환 |
| **HTML5 / MathML 3 & EPUB 3.3** | 지원 | 지원 | — | 독립 HTML5 + MathML 3 / SVG 차트, W3C EPUB 3.3 OCF(비압축 `mimetype` 검증) |
| **Markdown / JSON / 코퍼스 검색** | — | 지원 | — | 구조화 Markdown, 메타데이터 JSON, `Bloom256` + Block-Max WAND 비용 기반 검색 (`explain-query`) |

## 빠른 시작

요구 사양: 네이티브 빌드는 Rust `1.88` 이상, 로컬 WebAssembly 스튜디오는 Node.js `24` 이상이 필요합니다.

### Rust CLI

```bash
git clone https://github.com/AquilaXk/pgx2.git
cd pgx2
cargo build --release --locked -p pgx2-cli

# 합성 샘플 생성, 구조 검증, 무손실 라운드트립, PNG 렌더링, 픽셀 비교, PDF 내보내기
./target/release/pgx2-cli init-sample -o /tmp/sample.pages
./target/release/pgx2-cli validate /tmp/sample.pages --strict --json
./target/release/pgx2-cli roundtrip /tmp/sample.pages /tmp/roundtrip.pages
./target/release/pgx2-cli render-png /tmp/sample.pages /tmp/a.png --dpi 96
./target/release/pgx2-cli render-png /tmp/roundtrip.pages /tmp/b.png --dpi 96
./target/release/pgx2-cli render-diff /tmp/a.png /tmp/b.png --threshold 2.0 --diff-out /tmp/diff.png
./target/release/pgx2-cli export-pdf /tmp/sample.pages /tmp/sample.pdf --inspect
```

### Rust 라이브러리

`Cargo.toml`에 `pgx2`를 추가합니다.

```toml
[dependencies]
pgx2 = "1.0"
```

```rust
use pgx2::prelude::*;

let mut editor = PagesBuilder::a4_korean()
    .heading1("분기별 아키텍처 보고서")
    .paragraph("한글, English, 이모지 😀를 함께 조판하는 순수 Rust 문서 엔진입니다.")
    .build_editor()?;

let png_pages = editor.render_pages_png(&RenderOptions::default().with_dpi(96))?;
let (pdf_bytes, _, _) = editor.export_pdf_bytes(Some("분기별 보고서"))?;
```

`crates/pgx2/examples/` 실행 예제:

```bash
cargo run --locked -p pgx2 --example quickstart_build_render
cargo run --locked -p pgx2 --example inspect_and_audit
cargo run --locked -p pgx2 --example table_formulas_and_pdf
cargo run --locked -p pgx2 --example interop_roundtrip
```

### 로컬 브라우저 스튜디오

로컬 CSP 안전 브라우저 스튜디오(COOP/COEP 헤더, `default-src 'self'`, 외부 CDN·인라인 스크립트 없음)를 실행합니다.

```bash
npm run dev
```

## API & CLI

[`web/`](web/README.md)은 `web/dist/pgx2_wasm.wasm`을 감싸는 타입 지원 ESM 진입점, `WebAssembly.Memory` 제로카피 RGBA8 뷰, `PGXW` 바이너리 벡터 스트림, `createSample()` 합성 문서 생성, 프레임워크 어댑터, 호스트 셸 `MessagePort` 브리지를 제공합니다.

```ts
import {
  loadPgx2Wasm,
  WebGpuPageRenderer,
} from './web/src/index.js';

const mod = await loadPgx2Wasm();
const session = mod.createSample();

try {
  const frame = session.renderPageRgbaZeroCopy(0, 96);
  const renderer = new WebGpuPageRenderer(canvas);
  await renderer.init();
  renderer.present(frame);

  session.replaceUtf16(0, 0, '검토 완료\n');
  const pdfBytes = session.exportPdf();
  const savedPages = session.exportPages();
} finally {
  session.free();
}
```

로컬 ESM 진입점은 `web/src/index.js`, `web/src/renderer.js`, `web/embed/protocol.js`, `web/embed/host-fonts.js`, `web/src/adapters/react.js`, `web/src/adapters/vue.js`, `web/src/adapters/web-component.js`, `web/dist/pgx2_wasm.wasm`의 8개를 제공합니다.

<details>
<summary>CLI 서브커맨드 요약</summary>

| 명령어 | 역할 |
| :--- | :--- |
| `init-sample [-o <out.pages>]` | 제목·수식·표·차트·다국어를 포함한 합성 `.pages` 샘플 생성 |
| `roundtrip <in.pages> <out.pages>` | `.pages` 아카이브를 열어 무손실 재직렬화 |
| `validate <in.pages> [--strict] [--json]` | 컨테이너 상한·페이지네이션·표·차트·수식 구조 검증 |
| `inspect <in.pages>` | 아카이브 포맷, ZIP 엔트리 수, `.iwpv2` 암호화 메타데이터 검사 |
| `render-png <in.pages> <out> [--dpi N --parallel]` | 첫 페이지 또는 전체 페이지 병렬 PNG 래스터화 (`--font-dir`, `--font`, `--no-system-fonts`) |
| `render-diff <a.png> <b.png> [--threshold PCT --diff-out OUT]` | 픽셀 불일치율·MAE·RMSE·PSNR·8×8 SSIM JSON 출력 및 차이 PNG 생성(임계치 초과 시 종료 코드 `2`) |
| `export-pdf <in.pages> <out.pdf> [--title STR --inspect]` | `/FontFile2` 서브셋을 포함한 결정적 ISO 32000-1 PDF 1.7 내보내기 |
| `diff <a.pages> [b.pages] [--dpi N]` | 내장 `preview.jpg` 대비 시각 비교 또는 두 `.pages` 의미 비교 |
| `export-docx` / `import-docx` / `export-html` / `import-html` / `export-epub` / `import-epub` | OOXML `.docx`, HTML5/MathML, EPUB 3.3 양방향 변환 |
| `encrypt` / `decrypt` / `migrate-09` / `export-09` | `.iwpv2` 암호화·복호화 및 구형 '09 XML 양방향 변환 |
| `explain-query` / `query-corpus` | 비용 기반 쿼리 실행 계획 `EXPLAIN` 및 `Bloom256` + Block-Max WAND 검색 |
| `bench [--json] [--iterations N]` | 서브시스템 마이크로 벤치마크 또는 JSON 요약 출력 |
| `verify-hygiene [dir]` / `audit-host-readiness` / `fuzz-corpus` | 무의존·안전성·매니페스트 감사, 호스트 연동 점검, 결정적 변이 퍼저 |

</details>

## 벤치마크 & 시각 정합성

전체 픽스처별 정합성 표, 셀프 라운드트립 게이트, 핫 패스 벤치마크 상세는 [docs/PIXEL_PARITY_REPORT.md](docs/PIXEL_PARITY_REPORT.md)에서 확인할 수 있습니다.

- **교차 타깃 결정성 (`네이티브 CLI PNG == 브라우저 WASM RGBA8`, `0-LSB`)**: SIL OFL 번들 폰트(`assets/fonts/Carlito-Regular.ttf`) 기준으로 `npm test`에서 `100.000%`(`0` 바이트 차이) 일치를 검증합니다.
- **셀프 라운드트립 시각·벤치마크 게이트 (`ci.yml`)**: `init-sample` → `roundtrip` → `render-png` → `render-diff --threshold 2.0`(`0.0000%` 불일치, `SSIM = 1.0000`), `export-pdf` 2회 `cmp -s` 바이트 재현성, 플랫폼별(`linux` / `macos`) 워밍업·중앙값 기준선(`bench/baseline.json`) 대비 엄격 `<= 2.0x` 성능 회귀 래칫(`< 1ms` 단계만 `<= 500 us` 노이즈 플로어 허용, `ciMax` 우회 전면 금지)을 검사합니다.
- **내장 프리뷰 / QuickLook 시각 유사도 (`regression.yml`, 클라우드 CI 데스크톱 앱 렌더링 `0`건)**: **절대 물리 페이지 크기 검증(`39/39`, PNG 및 `pdfinfo` MediaBox `<= 2.0pt`)**, **이중선형 리사이즈 없는** 고정 DPI 비교(`<= 2px` 패딩/크롭), **`7/7` (`100.0%`)** PDF 멀티페이지 일치 + **`30/30`** `Properties.plist` 단일 이미지 `isMultiPage` 일관성 + **`24/24` 미비교 페이지 무결성 검증(맹점 페이지 `0`)**, 데스크톱 내보내기 PDF 1:1 비교 스크립트 `scripts/compare_real_app_oracle.py`(`--self-test` 검증), 단조 기준선 가드(`docs/visual-baseline.json`, [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md))를 강제합니다.
  - **Linux CI (`ubuntu-latest`, 번들 SIL OFL 폰트 팩 + 대체 메트릭 보정, `38`종 / `44` 비교 + `24/24` 무결성 검증 페이지)**: **`FG Exact` `9.05%`**, `fgSSIM8` `0.7482`(게이트 `>= 0.715`), `Ink IoU` `0.7592`(게이트 `>= 0.725`), `SSIM8` `0.9551`(게이트 `>= 0.940`), `fg within16` `30.67%` / `within16` `94.39%`, `MAE` `3.83`(문서 하한: `SSIM8 0.8524`, `fgSSIM8 0.3640`, `InkIoU 0.4524`).
  - **macOS CI (`macos-latest`, OS 시스템 폰트, `39`종 / `45` 비교 + `24/24` 무결성 검증 페이지)**: **`FG Exact` `10.21%`**, `fgSSIM8` `0.7929`(게이트 `>= 0.755`), `Ink IoU` `0.8012`(게이트 `>= 0.765`), `SSIM8` `0.9615`(게이트 `>= 0.945`), `fg within16` `35.62%` / `within16` `94.77%`, `MAE` `3.32`(문서 하한: `SSIM8 0.8842`, `fgSSIM8 0.5703`, `InkIoU 0.6082`; `--srgb-convert`: `SSIM8 0.9616`, `W16 95.39%`, `FG w16 41.12%`; `--srgb-convert --pdf-engine coregraphics`: `SSIM8 0.9465`, `fgSSIM8 0.7378`, `InkIoU 0.7630`; Tika 6종 변형 전원 구별 렌더링).
- **코퍼스·런 단위 AST 감사·옵트인 데스크톱 재오픈 경계**: `fixtures/samples/MANIFEST.sha256.tsv`는 **실제 문서 `42`종**(`40` 단일 `.pages`, `1` `.template`, `44`멤버 디렉터리 번들 `1`종; 시각 정합성 대상 `39`종 + 암호화 Fail-Closed `2`종 + `.template` `1`종; IWA 객체 `20,769/20,769` = **`100.00%`** 처리)과 합성 `.pages` `10`종 총 `95`개 파일을 SHA-256으로 고정합니다([docs/SAMPLES_CATALOG.md](docs/SAMPLES_CATALOG.md), [docs/FEATURE_SAMPLE_MATRIX.md](docs/FEATURE_SAMPLE_MATRIX.md)). Linux·macOS CI는 **런 단위 구조적 AST 감사**(`pgx2-corpus::StyledRunAst`: 런 텍스트, 폰트 패밀리·크기, 굵게·기울임·밑줄·취소선, 색상, 위·아래 첨자, 하이퍼링크 URL, 각주 마커)와 무수정 라운드트립 및 편집 후 저장 재오픈 검증(`reopen_edit_visual_parity` 편집 후 AST/텍스트 일치 + `SSIM >= 0.9999` 프리뷰 정합성, `pgx2-cli validate --strict`, `pgx2-cli diff`, `pgx2-cli render-diff --threshold 0.5`), macOS QuickLook(`qlmanage -t`) 썸네일 생성을 강제합니다. 대화형 데스크톱 참조 뷰어 재오픈(`.github/workflows/pages-reopen-macos.yml` / `scripts/verify_pages_reopen_macos.sh`)은 셀프호스트 `[self-hosted, macOS, pages-app]` 러너의 수동 `workflow_dispatch` 전용이며(클라우드 CI 자동 실행 `0`건, `scripts/check_release_workflow.py`가 불변식 검증) 비대화형 macOS TCC/Automation 차단 시 우회 없이 Fail-Closed 동작합니다.
- **HEIC / ISOBMFF 미디어 처리 범위(Zero-3P 트레이드오프)**: `pgx2-image`는 순수 Rust로 ISOBMFF 컨테이너(`ftyp`, `meta`, `pitm`, `iinf`/`infe`, `iprp`/`ipco` [`ispe`, `irot`, `imir`, `colr`, `pixi`, `auxC`, `hvcC`, `av1C`], `ipma`, `iloc` [파일 오프셋·`idat`], `idat`, `iref` [`thmb`, `cdsc`, `dimg`, `auxl`], `mdat`)를 `SecurityBudget` 하에서 파싱해 내장 JPEG/PNG 미리보기·EXIF·ICC·정확한 `irot`+`imir` 방향을 추출합니다. 특허 코덱인 HEVC/H.265 비트스트림 디코딩은 클린룸 순수 Rust 범위 밖으로 명시하고 조용한 누락 대신 구조화 `MediaContainerDiagnostic` 및 `PagesWriteLoss`를 반환합니다.
- **`2.0.0` 공개 API 통합 및 SemVer 거버넌스**: `v2.0.0`(ABI `0x0200_0000`)은 `22`개 배포 라이브러리 크레이트 그래프를 유지하면서 문서화된 공개 API 항목을 `2,653`개(`pgx2` 루트 `102`개)에서 **`1,444`개(`-45.6%` 축소, `pgx2` 퍼사드 루트 `95`개/`437`항목 + `pgx2-contracts` 공유 계약 `177`항목 + 퍼사드 재노출 `61`종 임베더 타입 `830`항목)**로 통합하고 `Editor` 필드 캡슐화, 확장 가능 구조체 `66`종·열거형 `22`종 `#[non_exhaustive]` 적용, `PdfExportConfig` 볼드 폰트 통합을 완료했습니다([docs/V2_API_MIGRATION_PLAN.md](docs/V2_API_MIGRATION_PLAN.md), [CHANGELOG.md](CHANGELOG.md)). `scripts/run_semver_checks.sh`(`22/22`) 및 `scripts/public_api_snapshot.py --check`로 `2.x` SemVer 기준선을 강제하며, 바이너리 빌드와 분리된 Fail-Closed 태그 배포(`.github/workflows/release.yml`, `scripts/check_release_workflow.py`) 및 HTTP 429 재시도(`scripts/publish_crates.sh`)를 갖췄습니다. `security.yml`은 확장된 최소 시드(`fuzz/corpus/<target>/`)와 RSS 상한(`-rss_limit_mb=2048`)으로 `cargo-fuzz` 타깃 `6`종(푸시 `5초`, 주간 스케줄 `60초`)을 실행합니다.

<details>
<summary>핫 패스 벤치마크 요약 (<code>cargo bench -p pgx2 --bench pgx2_hotpaths --locked</code>)</summary>

| 서브시스템 벤치마크 | 기준 구현 | 최적화 구현 | 실측 가속 / 절감 |
| :--- | :---: | :---: | :---: |
| JPEG 지연 헤더 프로브 (실측 JPEG 18개) | `72,817 us` | `7 us` | **`10,402.4x`** |
| 4x4 POPCNT 서브픽셀 래스터라이저 (`512p`) | `645,575.7 us` | `244.6 us` | **`2,639.48x`** |
| 표 병합 비트셋 슬라이서 (`512`행, 병합 `48`개) | `21,444.8 us` | `47.8 us` | **`448.71x`** |
| 수식 엔진 Dirty-DAG 재계산 (`1,026`개 수식) | `2,530.1 us` | `14.7 us` | **`172.02x`** |
| 키 입력 CoW 인플레이스 패치 (`180`문단) | `1,076 us` | `61 us` | **`17.64x`** |
| BNC v5 POPCNT 컬럼 투영 (`4,096`행) | `1,855.4 us` | `144.9 us` | **`12.81x`** |
| 와이어 비트마스크 투영 (`366 KB` 페이로드) | `12 us` | `< 1 us` | **`12.00x`** |
| `BitRankUtfIndex` (`304 KB` UTF-8/16) | `282 us` (`7.30 MB`) | `95 us` (`114 KB`) | **`2.97x` 속도, `64.0x` 메모리 절감** |
| FFI 세대 핸들 아레나 조회 | `748 us` | `167 us` | **`4.48x`** |
| Snappy SWAR 해제 (`128 KiB` / `304 KiB`) | — | `24.3 us` / `30 us` | **`~5.4-10.1 GB/s`** |

</details>

## 아키텍처

`pgx2`는 와이어 파싱, 문서 편집, 타이포그래피, 레이아웃, 래스터화, 호스트 바인딩을 27개 계층 크레이트로 분리해 비순환 의존성과 컴파일 타임 `#![forbid(unsafe_code)]`를 강제합니다.

<details>
<summary>저장소 구조</summary>

```text
pgx2/
├── assets/
│   ├── pgx2-logo.svg        # 프로젝트 SVG 로고
│   └── fonts/               # SIL OFL 1.1 Carlito 기준 폰트 (OS 무관 결정적 렌더링)
├── crates/
│   ├── pgx2-contracts/      # SecurityBudget 상한, Q26Pt/PgMicroPt 기하, 기능 매니페스트
│   ├── pgx2-snappy/         # SWAR 역참조 복사 Snappy 프레이밍 (0x00)
│   ├── pgx2-wire/           # 스키마 없는 Protocol Buffers v2 와이어 보존·투영
│   ├── pgx2-container/      # 강화 ZIP/번들 리더·라이터
│   ├── pgx2-crypto/         # .iwpv2 PBKDF2-HMAC-SHA1, AES-128-CBC, 상수 시간 HMAC-SHA1
│   ├── pgx2-legacy09/       # 구형 '09 XML/gzip 문서 브리지
│   ├── pgx2-model/          # IWA 아카이브 문서 모델·무손실 슬롯 저장
│   ├── pgx2-edit/           # BitRankUtfIndex, 원자적 Undo/Redo, 변경 추적
│   ├── pgx2-font/           # TTF/TTC/OTF, COLR/CPAL, sbix 이모지, fvar/avar/gvar/hvar 가변 폰트
│   ├── pgx2-shaping/        # GSUB/GPOS/BiDi 텍스트 셰이핑
│   ├── pgx2-image/          # PNG, JPEG, TIFF, GIF, BMP 디코딩·지연 헤더 프로브
│   ├── pgx2-drawable/       # 24종 기하 도형·7종 마스크 프리셋
│   ├── pgx2-table/          # IEEE 754-2008 BID128·BNC v5 표 모델
│   ├── pgx2-calc/           # 340+ 수식 엔진·Dirty-DAG 재계산
│   ├── pgx2-chart/          # 14종 2D·이중 축 차트 렌더링
│   ├── pgx2-equation/       # TeX/LaTeX/MathML 수식 조판기
│   ├── pgx2-layout/         # 워드프로세서·페이지 레이아웃 이중 모드 페이지네이션
│   ├── pgx2-raster/         # 64x64 타일 4x4 POPCNT 서브픽셀 래스터라이저 (wasm32 호환)
│   ├── pgx2-pdf/            # /FontFile2 서브셋·인라인 이모지 XObject PDF 1.7 출력기
│   ├── pgx2-query/          # CostBasedQueryPlanner, Bloom256, Block-Max WAND 검색
│   ├── pgx2-interop/        # OOXML .docx/OMML, HTML5/MathML, EPUB 3.3 변환기
│   ├── pgx2-ffi/            # 제로 unsafe 세대 u64 핸들 테이블 C-ABI (pgx2.h)
│   ├── pgx2-wasm/           # wasm32-unknown-unknown cdylib·PGXW 바이너리 커맨드 스트림
│   ├── pgx2-corpus/         # 검증된 블랙박스 코퍼스 러너
│   ├── pgx2/                # 고수준 퍼사드 크레이트·핫 패스 벤치마크 스위트
│   ├── pgx2-cli/            # init-sample, validate, render-diff, inspect, render, pdf, verify-hygiene, bench CLI
│   └── pgx2-conformance/    # 차분 적합성 검증기·구조화 변이 퍼저
├── bench/                   # 커밋된 릴리즈 벤치마크 기준선 (`bench/baseline.json`)
├── docs/                    # 아키텍처 명세, 픽셀 정합성 보고서, 기능 매트릭스, API 스냅샷, 정책 결정 기록
├── fixtures/samples/        # SHA-256 검증 매니페스트 76항목 (실제 문서 23종 [단일 21 + 템플릿 1 + 번들 1/44파일] + 합성 10종)
├── fuzz/                    # 워크스페이스 제외 `cargo-fuzz` 크레이트 (libFuzzer 타깃 6종, 루트 Cargo.lock 외부 크레이트 0개 유지)
├── specs/                   # 순수 Rust 와이어·아키텍처 명세 (01..14)
├── scripts/                 # build_all.sh, visual_diff_corpus.sh, visual_parity_apple_pages.py
├── web/                     # 로컬 WASM 스튜디오, 임베드 RPC, 어댑터, PROVENANCE.json
└── .github/workflows/       # SHA 고정 CI, Security(Trivy+Semgrep), Regression, Release
```

</details>

## 개발

전체 빌드, 위생 감사, 시각 정합성 게이트, WASM 빌드, 로컬 스튜디오 검증을 한 번에 실행합니다.

```bash
./scripts/build_all.sh
```

개별 게이트 실행:

```bash
# 포맷, 엄격 Clippy, 엄격 Rustdoc, 전체 타깃 테스트 및 닥테스트
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --all-targets --locked
cargo test --workspace --doc --locked

# 저장소 위생 감사, 호스트 연동 감사, 셀프 라운드트립 시각 검증
cargo build --release --locked -p pgx2-cli
./target/release/pgx2-cli verify-hygiene .
./target/release/pgx2-cli audit-host-readiness
./scripts/visual_diff_corpus.sh

# 브라우저 WASM 빌드, 프로비넌스 검증, E2E + 0-LSB 정합성, 스튜디오 자가 점검
npm run build
npm run verify:provenance
npm test
node web/dev-server.mjs --check
```

## 문서

- [docs/ARCHITECTURE_SPEC.md](docs/ARCHITECTURE_SPEC.md): 핵심 아키텍처 불변량과 `specs/` 14개 명세 색인
- [docs/FEATURE_SAMPLE_MATRIX.md](docs/FEATURE_SAMPLE_MATRIX.md): 실제 코퍼스 23종 문서별 기능 커버리지 및 IWA 객체 커버리지 텔레메트리
- [docs/PIXEL_PARITY_REPORT.md](docs/PIXEL_PARITY_REPORT.md): 이중 플랫폼(Linux CI·macOS) 멀티페이지 시각 정합성 지표, `0-LSB` Native==WASM 검증, 번들 Carlito 기준 폰트, 핫 패스 벤치마크
- [docs/QUALITY_QUEUE.md](docs/QUALITY_QUEUE.md): 최악 픽스처 품질 큐, 원인 분석 및 단조 회귀 래칫 정책
- [docs/policy-decisions.md](docs/policy-decisions.md): Zero-3P, 메모리 안전성, 번들 OFL 폰트, SHA 고정 공급망 정책
- [web/README.md](web/README.md): 로컬 WebAssembly 스튜디오, 호스트 셸 `MessagePort` RPC, `host-fonts-v1`, 프로비넌스 검증
- [PROVENANCE.md](PROVENANCE.md) · [CONTRIBUTING.md](CONTRIBUTING.md) · [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md) · [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)

## 피드백

버그나 렌더링 불일치를 발견했다면 [이슈를 등록](https://github.com/AquilaXk/pgx2/issues/new/choose)해 주세요. 질문, 아이디어, 연동 메모는 [Discussions](https://github.com/AquilaXk/pgx2/discussions)를 이용해 주세요. `pgx2`가 도움이 되었다면 스타로 응원해 주세요.

## 후원

`pgx2`는 무료 오픈소스입니다. 후원금은 엔진 개발과 CI 유지 보수에 쓰입니다. 후원은 [github.com/sponsors/AquilaXk](https://github.com/sponsors/AquilaXk)에서 할 수 있습니다.

### 후원자

이름을 올려 보세요 — [후원자 되기](https://github.com/sponsors/AquilaXk).

## 보안

취약점은 공개 이슈 대신 [SECURITY.md](SECURITY.md) 절차에 따라 비공개로 제보해 주세요.

## 라이선스

`pgx2`는 [MIT 라이선스](LICENSE)로 배포됩니다.

- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md): 번들 SIL OFL 1.1 Carlito 폰트 고지, 코퍼스 픽스처 출처, 런타임 폰트 탐색 안내
- [fixtures/samples/MANIFEST.sha256.tsv](fixtures/samples/MANIFEST.sha256.tsv): 모든 코퍼스 픽스처의 SHA-256 검증 매니페스트
