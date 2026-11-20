# Pado v1.0 공개 릴리스 계획서

- **작성일:** 2026-11-20
- **기준 커밋:** `main` (`8f9385f`) 및 `ROADMAP.md` "11. 출시 조건"·"출시 순서"
- **확정 사항 (2026-11-20):**
  - **코드 서명 우선순위:** 1순위 SignPath Foundation(오픈소스 무료) → 2순위 Microsoft Azure Artifact Signing(구 Trusted Signing) → 3순위 OV/IV 코드 서명 인증서.
  - **설치 형식:** Windows MSI(WiX), 사용자별 설치(`perUser`).
  - **레거시 제거:** v1.0에서 Tauri·React 화면(`src/`, `src-tauri/`, `index.html`, `vite.config.ts`, `package.json`의 legacy 스크립트) 완전 제거.
  - **원칙:** 허용적 라이선스 도구·크레이트만 사용, 자체 서버·텔레메트리 없음, ROADMAP "지킬 숫자"(전용 메모리 150MB 이하·첫 화면 0.5초 이하·기본 프로세스 1개) 유지.

---

## 1. 코드 서명 (Code Signing) 조사 및 사용자 절차

### 1.1 후보 비교 (공식 정책 및 비용)

| 순위 | 서비스 | 자격 조건 (한국 기준) | 비용 | 핵심 제약·특징 | 출처 URL |
|---|---|---|---|---|---|
| **1순위** | **SignPath Foundation** | **공개(public) 저장소 필수**, OSI 승인 오픈소스 라이선스(GPL-3.0-or-later 적합, 상용 듀얼라이선스 금지), 이미 서명 대상 형식(MSI)으로 릴리스된 빌드 존재, 투명한 Code Signing Policy 공개, GitHub MFA 필수 | **무료** | • 게시자명이 `SignPath Foundation`으로 표기됨<br>• GitHub Actions(`windows-latest`) 등 신뢰된 CI 빌드만 서명(로컬 빌드 서명 불가)<br>• 심사 기간: **약 1주일**(수동 심사) | • `https://signpath.org/open-source/`<br>• `https://signpath.io/docs/integrations/github-actions/` |
| **2순위** | **Microsoft Azure Artifact Signing** (구 Trusted Signing) | **한국 법인·등록 단체(Organization)만** Public Trust 지원.<br>**한국 개인 개발자·개인사업자는 미지원**(미국·캐나다 개인만 허용) | Basic **$9.99/월** (월 5,000건 포함, 초과 $0.005/건)<br>+ 유료 Azure 구독 필수 | • 법인/단체가 없다면 한국 개인은 Public Trust 통과 불가 → 사실상 1순위(SignPath) 또는 3순위(IV/OV)로 이동<br>• Microsoft 자체 CA라 SmartScreen 즉시 신뢰도 유리 | • `https://learn.microsoft.com/en-us/azure/artifact-signing/`<br>• `https://azure.microsoft.com/en-us/pricing/details/artifact-signing/` |
| **3순위** | **OV / IV 코드 서명 인증서** (SSL.com, Sectigo, DigiCert) | 법인(OV) 또는 개인(IV, SSL.com·Sectigo 등 지원) 신원 검증 | • SSL.com: **$129~$230/년** (+ eSigner 클라우드 HSM 구독)<br>• Sectigo: **$220~$350/년**<br>• DigiCert: **$439~$696/년** | • CA/B Forum 규정상 FIPS USB 토큰 또는 클라우드 HSM(eSigner·KeyLocker) 필수<br>• 최대 유효기간 458~460일(매년 갱신)<br>• 초기 SmartScreen 평판 누적 필요 | • `https://www.ssl.com/certificates/code-signing/`<br>• `https://www.digicert.com/signing/code-signing-certificates` |

### 1.2 CI 연동 방식 (SignPath Foundation 기준)
1. `.github/workflows/release.yml`에서 `windows-latest` 러너가 `pado.exe`와 `Pado-<ver>-x64.msi`를 빌드하고 `actions/upload-artifact`로 업로드.
2. 공식 액션 `signpath/github-action-submit-signing-request`가 아티팩트 ID를 SignPath.io로 제출(`SIGNPATH_API_TOKEN`, `SIGNPATH_ORG_ID` 시크릿 사용).
3. SignPath 백엔드가 GitHub 빌드 출처(저장소·브랜치·태그·워크플로)를 직접 검증 후 HSM으로 서명한 바이너리·MSI를 반환.
4. 서명 승인 전까지는 시크릿이 비어 있으면 서명 단계를 건너뛰고 미서명 프리릴리스(예: `v1.0.0-rc.1`)를 빌드할 수 있게 조건부로 구성한다.

### 1.3 사용자가 직접 해야 하는 일 (단계별 체크리스트)
1. **R7(레거시 제거) + R1(MSI 빌드) + R8(`docs/code-signing-policy.md`, `README.md`) 완료 후 저장소 공개 전환:**
   - GitHub 저장소 `WRL-SPR/pado`를 `Private` → `Public`으로 전환(SignPath Foundation 필수 선결 조건).
   - 전환 전 민감 정보·내부 메모·불필요한 개인 경로가 커밋/문서에 없는지 확인(R5 보안 점검 결과 반영).
2. **GitHub 계정 및 저장소 보안 설정:**
   - 유지관리자 GitHub 계정에 **MFA(2단계 인증)** 활성화.
   - `main` 브랜치 보호 규칙(PR·CI 통과 필수) 설정.
3. **첫 공개 프리릴리스 발행 (`v1.0.0-rc.1`, 미서명):**
   - SignPath는 "서명하려는 형식(MSI)으로 이미 공개된 릴리스"를 요구하므로 태그 `v1.0.0-rc.1`을 푸시해 CI가 GitHub Releases에 MSI를 올리게 함.
4. **SignPath Foundation 신청:**
   - `https://signpath.org/open-source/`에서 프로젝트 등록(저장소 URL, GPL-3.0-or-later, `docs/code-signing-policy.md` 링크, 커미터·승인자 목록 제출).
   - 약 1주일 심사 대기 및 메일 질의 응답.
5. **승인 후 GitHub Secrets 등록:**
   - SignPath 포털에서 프로젝트·서명 정책 생성 후 `SIGNPATH_ORG_ID`, `SIGNPATH_API_TOKEN`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_SIGNING_POLICY_SLUG`를 GitHub Repository Secrets에 등록.
   - 업데이트 매니페스트 서명용 `minisign` 키 쌍을 로컬에서 1회 생성(`minisign -G`) → 공개키는 코드에 커밋, 개인키·암호는 GitHub Secrets(`PADO_UPDATE_MINISIGN_KEY`, `PADO_UPDATE_MINISIGN_PASS`)에 등록.
6. **(SignPath 거절 시 대안 실행):**
   - 법인/단체가 있으면 Azure Artifact Signing 계정 생성·Organization Validation 신청.
   - 개인이면 SSL.com IV + eSigner 클라우드 서명 구매 후 `release.yml`의 서명 스텝만 교체.

---

## 2. R1 세부 설계: Windows MSI 설치 파일 (WiX)

### 2.1 도구 선택 및 라이선스 검토
- **선택: WiX Toolset v5 (`dotnet tool install --global wix --version 5.0.2`) + 직접 작성한 `installer/pado.wxs`.**
  - **WiX v5 라이선스:** **MS-RL(Microsoft Reciprocal License)**, 순수 오픈소스이며 추가 유지비 없음. WiX로 생성한 MSI는 도구 소스의 파생물이 아니므로 Pado의 GPL-3.0-or-later 배포와 충돌하지 않는다.
  - **WiX v6을 쓰지 않는 이유:** WiX v6+는 바이너리 사용에 **Open Source Maintenance Fee(OSMF)** EULA를 도입해 정책 변동·상업적 예외 해석 부담이 생긴다.
  - **`cargo-wix`를 쓰지 않는 이유:** 구형 WiX v3 기반이며, `windows-latest` CI에서 WiX v5 CLI(`wix build`)를 직접 호출하는 편이 더 단순하고 안정적이다.
- 출처 URL: `https://wixtoolset.org/`, `https://docs.firegiant.com/wix/`

### 2.2 포함 파일 점검 (코드 기준)
현재 `crates/pado-native/src`를 점검한 결과, UI 자산은 이미 실행 파일 안에 **컴파일 타임 내장**되어 있다:
- 폰트(`Pretendard-Regular.otf`, `Pretendard-SemiBold.otf`): `crates/pado-native/src/ui.rs:54-55` (`include_bytes!`)
- 아이콘(46개 SVG): `crates/pado-native/src/ui.rs:30` (`include_bytes!`)
- 다국어 카탈로그(`ko.json`, `en.json`): `crates/pado-native/src/i18n.rs:83-84` (`include_str!`)
- 테마(`pado-ink-color-theme.json`, `pado-paper-color-theme.json`): `crates/pado-native/src/theme.rs:58-66` (`include_str!`, R7에서 `crates/pado-native/assets/themes/`로 이동 필수)

따라서 MSI 설치 디렉터리(`%LOCALAPPDATA%\Programs\Pado\`)에는 **3개 파일만** 배치하면 된다:
1. `pado.exe` — 릴리스 빌드된 `pado-native.exe`를 복사·개명. `crates/pado-native/build.rs`에서 `winres`(MIT) 또는 `embed-resource`(MIT)로 `assets/pado.ico`와 Windows 버전 정보(ProductName, FileVersion, Copyright) 내장.
2. `LICENSE` — GPL-3.0-or-later 전문.
3. `THIRD_PARTY_NOTICES.md` — 폰트(OFL), 아이콘(ISC), 테마(MIT), 크레이트 라이선스 고지.

### 2.3 설치·연결·업그레이드·제거 사양 (`installer/pado.wxs`)
- **사용자별 설치 (`Scope="perUser"`):** 관리자 권한(UAC) 없이 `%LOCALAPPDATA%\Programs\Pado\`에 설치.
- **시작 메뉴:** `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Pado.lnk` 생성(아이콘 `pado.ico`, 작업 디렉터리 `%USERPROFILE%`).
- **사용자 PATH 등록:** `HKCU\Environment\Path`에 `[INSTALLFOLDER]` 추가(`Action="set" Part="last" Permanent="no"`) → 터미널에서 `pado .` 또는 `pado <파일>` 즉시 실행.
- **파일·폴더 열기 연결 (HKCU, 관리자 불필요):**
  - 탐색기 폴더 우클릭: `HKCU\Software\Classes\Directory\shell\Pado` ("Pado로 열기" / "Open with Pado", 명령 `"<INSTALLFOLDER>pado.exe" "%1"`)
  - 탐색기 폴더 배경 우클릭: `HKCU\Software\Classes\Directory\Background\shell\Pado` (`"%V"`)
  - 파일 우클릭: `HKCU\Software\Classes\*\shell\Pado` (`"%1"`)
  - *(확장자 기본 앱 강제 점유는 하지 않고 컨텍스트 메뉴만 등록해 사용자의 기존 편집기 연결을 건드리지 않는다.)*
- **업그레이드·다운그레이드:** 고정 `UpgradeCode` GUID(최초 생성 후 영구 불변) + `<MajorUpgrade AllowDowngrades="yes" />`로 새 버전 자동 덮어쓰기 및 문제 시 이전 MSI 재설치(롤백) 지원.
- **제거 시 사용자 데이터 보존:** MSI는 오직 `%LOCALAPPDATA%\Programs\Pado\`와 자신이 등록한 바로가기·HKCU 레지스트리만 제거한다. 사용자 데이터 폴더(`%LOCALAPPDATA%\Pado\` — `settings.json`, `state.json`, 작업 기록, 작업판, 기억, 체크포인트, 프로필)는 **절대 삭제하지 않는다.**
- **버전 단일 원본:** 루트 `Cargo.toml`의 `[workspace.package] version`에서 WiX 변수 `-d Version=<ver>`를 주입.

### 2.4 CI 빌드 파이프라인 (`.github/workflows/release.yml`)
- 트리거: `push.tags: ["v*.*.*"]` 및 수동 `workflow_dispatch`.
- 단계:
  1. `windows-latest` 체크아웃 → `stable-x86_64-pc-windows-msvc` 설치 → `cargo test --release --workspace` → `cargo build --release -p pado-native`.
  2. `.NET 8` + `dotnet tool install --global wix --version 5.0.2` 설치.
  3. `wix build installer/pado.wxs -arch x64 -d Version=$VER -d ExePath=... -o dist/Pado-$VER-x64.msi`.
  4. `SIGNPATH_API_TOKEN` 설정 시 `pado.exe` 및 `Pado-$VER-x64.msi` SignPath 서명 요청(미설정 시 미서명 아티팩트로 진행).
  5. SHA-256 체크섬(`SHA256SUMS.txt`) 생성 + R3의 `latest.json` 및 `latest.json.minisig` 생성(키 존재 시).
  6. GitHub Releases 발행(`softprops/action-gh-release`, `-rc` 태그는 `prerelease: true`).

---

## 3. R3 세부 설계: 네이티브 자동 업데이트

Tauri 제거(R7)에 따라 Tauri updater를 대체하는 경량 네이티브 업데이터를 `pado-core`에 직접 구현한다.

### 3.1 매니페스트 및 암호화 서명
- **서명 방식:** `minisign-verify` (MIT, 순수 Rust, 무의존성 초경량) 사용.
  - GitHub Releases의 고정 최신 엔드포인트: `https://github.com/WRL-SPR/pado/releases/latest/download/latest.json` 및 `latest.json.minisig`.
  - 매니페스트 JSON 스키마:
    ```json
    {
      "version": "1.0.1",
      "pub_date": "2026-12-01T00:00:00Z",
      "notes_ko": "버그 수정 및 성능 개선",
      "notes_en": "Bug fixes and performance improvements",
      "msi_url": "https://github.com/WRL-SPR/pado/releases/download/v1.0.1/Pado-1.0.1-x64.msi",
      "sha256": "<64-hex>",
      "size": 48000000
    }
    ```
  - 공개키는 `crates/pado-core/src/updater.rs`에 상수로 고정.
  - **2중 검증:** (1) `latest.json`의 `minisign` 서명 검증 통과 → (2) `msi_url` 호스트 허용 목록(`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, `desktop.rs`와 동일 패턴) + HTTPS 강제 + 크기 상한(128MiB) → (3) 내려받은 MSI의 SHA-256과 매니페스트 `sha256` 일치 검증.

### 3.2 확인 주기 · 오프라인 모드 · 사용자 동의 · 롤백
- **확인 주기:**
  - 설정 키 `pado.update.autoCheck` (기본 `true`).
  - 앱 시작 10초 뒤 백그라운드 스레드에서 1회 확인하되, `state.json`의 `last_update_check_ms` 기준 **24시간 이내**이면 건너뛴다(불필요한 네트워크 호출·시작 지연 0).
  - 설정 → 일반 → **"업데이트 확인"** 버튼으로 수동 즉시 확인 가능.
- **오프라인 모드(R4 `pado.network.offline`) 연동:**
  - `pado.network.offline == true`이면 자동 확인을 완전 생략하고, 수동 버튼 클릭 시에도 네트워크 요청 없이 `"오프라인 모드에서는 업데이트를 확인하지 않아요"` 안내만 표시.
- **사용자 동의 후 설치:**
  - 새 버전 감지 시 상태바·설정 화면에 `"새 버전 v1.0.1이 있어요"` 알림 표시(자동 다운로드·자동 설치 금지).
  - 사용자가 **"업데이트 설치"** 클릭 → Windows `TaskDialog`(`ui::ask`)로 버전·변경 요약·SHA-256 앞 16자 확인 → 승인 시 `%TEMP%\pado-update\Pado-<ver>-x64.msi`로 내려받고 해시 검증.
  - 미저장 편집 탭이 있으면 먼저 저장/닫기 확인 후 `msiexec /i "<msi_path>" /passive /l*v "%TEMP%\pado-update\install.log"` 실행 및 현재 Pado 프로세스 정상 종료(살아남는 터미널 데몬은 유지).
- **롤백:**
  - 설치 도중 오류 발생 시 Windows Installer 트랜잭션이 자동으로 기존 버전 상태로 롤백.
  - 설치 후 기능 이상 시 GitHub Releases에서 직전 버전 MSI를 내려받아 실행하면 `AllowDowngrades="yes"`로 즉시 다운그레이드 가능(사용자 데이터 폴더 무손상).
- **성능 목표:** 확인 미실행/오프라인 시 메모리·시작 시간 영향 0. `minisign-verify` 추가 바이너리 크기 50KB 미만.

---

## 4. R7 세부 설계: 레거시 Tauri·React 화면 제거

### 4.1 삭제 전 필수 자산 이동 (누락 시 빌드 실패!)
코드 점검 결과 `crates/pado-native`가 레거시 경로를 직접 참조하는 곳이 2곳 있다:
1. **테마 JSON 및 라이선스:** `src/themes/{pado-ink-color-theme.json, pado-paper-color-theme.json, LICENSE}` → `crates/pado-native/assets/themes/`로 이동하고 `crates/pado-native/src/theme.rs:59,66`의 `include_str!` 경로 수정.
2. **Windows 앱 아이콘:** `src-tauri/icons/icon.ico`(및 `icon.png`) → `crates/pado-native/assets/pado.ico`로 이동(R1 MSI·`build.rs`에서 사용).

### 4.2 제거 대상 파일·디렉터리 목록
- 디렉터리 전체 삭제: `src/`, `src-tauri/`, `public/`(`tauri.svg`, `vite.svg`)
- 루트 설정 파일 삭제: `index.html`, `vite.config.ts`, `tsconfig.json`, `tsconfig.node.json`, `package-lock.json`
- `package.json` 축소: `dependencies`·`devDependencies`·`overrides` 전체 제거(Monaco·React·Tauri·Vite 의존성 0개), `scripts`는 `dev`, `build`, `test:native` 3개만 유지(`dev:web`, `build:web`, `dev:legacy`, `build:legacy`, `preview`, `tauri` 제거). *(Node.js는 내장 모듈만 쓰는 `scripts/native.mjs`용 선택 편의 스크립트로만 남김.)*
- `Cargo.toml`: `exclude = ["src-tauri"]` 줄 제거.

### 4.3 네이티브 미이관 레거시 전용 기능 점검표 (코드 기준)

| 레거시 파일 | 기능 | 네이티브 현재 상태 | v1.0 판정 및 사유 |
|---|---|---|---|
| `src/agents/BrowserPane.tsx`, `src-tauri/src/browser.rs`, `login.rs` | 창 내부 임베디드 WebView2 브라우저 & 개인 브라우저 쿠키 빌려주기 | 네이티브는 격리된 별도 Edge 창 + DevTools 에이전트 커서(`taskbrowser.rs`, `agentcursor.rs`) 사용 | **버림(1.0 제외):** WebView2 의존성 제거로 1프로세스·90MB 가벼움 유지. 로그인 빌려주기는 필요 시 1.1+ 재검토 |
| `src/agents/ServoPane.tsx`, `src-tauri/src/servo.rs`, `servoQueue.ts` | Servo 브라우저 임베딩 시험 코드 | 미이관(실험 단계) | **버림(제거):** 실험 코드. 자체 엔진은 `docs/pado-engine-plan.md` 별도 트랙 |
| `src/components/ExtensionsView.tsx`, `src/editor/extensions.ts`, `src-tauri/src/extensions.rs` | Open VSX VSIX 확장 설치기 | 네이티브는 확장 미실행(ROADMAP 클린룸 내장 원칙) | **버림(제거):** 메모리·보안 원칙상 1.0 범위 밖 |
| `src/lsp/servers.ts`, `src-tauri/src/lsp.rs` | 앱 내 npm 기반 언어 서버 자동 설치 UI | `pado-lsp`가 기존 설치/PATH 서버 자동 연결. 자동 설치 UI만 미이관 | **1.0은 안내로 대체(1.1 이관 검토):** 설치 명령 안내 + PATH 감지로 충분 |
| `src/agents/Scorecard.tsx` | 비교 모드 후보별 테스트·교차 검토 자동 실행 | 네이티브 비교 점수표는 위험 신호·바뀐 양·시간·토큰 표시 완료 | **1.1로 미룸:** 현행 비교 점수표 + 개별 검토로 1.0 충분 |
| `src/agents/AgentLog.tsx` | 하단 패널 원본 JSON 이벤트 스트림 뷰어 | 대화에 접힌 도구 줄로 표시 | **버림(제거):** 디버깅 전용 UI |
| `src/agents/boardLogic.ts`, `src-tauri/src/{board,gate,space,...}.rs` | 백엔드·작업판 규칙 중복 구현 | `pado-board`·`pado-core`로 완전 이관 완료 | **버림(중복 제거)** |

### 4.4 문서·CI 갱신 범위 (R7)
- `README.md`: `src/themes/LICENSE` → `crates/pado-native/assets/themes/LICENSE`, WebView2·`npm install`·`dev:legacy` 언급 제거.
- `THIRD_PARTY_NOTICES.md`: React·Monaco·Tauri·xterm·Vite 항목 제거.
- `.github/workflows/ci.yml`: 기존 그대로 동작 확인(이미 `node scripts/native.mjs test`가 `npm install` 없이 동작).

---

## 5. R8 세부 설계: 공개 준비

### 5.1 문서 갱신 범위
- **`README.md`:**
  - 상단 스크린샷(`docs/images/pado-main.png`, 구 Tauri 화면)을 **네이티브 Pado Ink 실물 스크린샷 + 15초 데모 GIF**로 교체.
  - "개발 중 / 설치 파일 없음" 문구를 **v1.0 MSI 설치 링크(GitHub Releases)**와 소스 빌드 안내로 교체.
  - `ROADMAP.md` "출시 조건"에 맞춰 "자체 서버·텔레메트리 없음, 오프라인 모드 지원, SignPath 코드 서명" 명시.
  - 해외 사용자(Show HN/Reddit 대비)용 요약 영문 섹션 또는 `README.en.md` 링크 추가.
- **`docs/features.md`:**
  - 레거시 전용 기술(Monaco, Open VSX 확장, WebView2 내장 브라우저, 폐기된 "목표 모드") 삭제.
  - 네이티브 신규 기능(멀티버퍼 검토·구역별 수락/되돌리기, 로컬 3단계 탭 완성, 살아남는 터미널, 파일 바뀜 알림, 최근 행동 문맥, 팀 MCP, 한국어/영어 UI, 오프라인 모드, 자동 업데이트) 반영.
- **`docs/code-signing-policy.md` (신규, SignPath Foundation 제출용):**
  - 영문(권장) + 한국어 요약: 무료 코드 서명 제공자(SignPath Foundation), 서명 대상 바이너리(`pado.exe`, `Pado-*-x64.msi`), 팀 역할(Committer / Reviewer / Approver), 빌드 출처(GitHub Actions 전용), 개인정보 보호 원칙 명시.
- **`CHANGELOG.md` (신규):**
  - Keep a Changelog (`https://keepachangelog.com/ko/1.1.0/`) + SemVer 2.0.0 형식.
  - `[1.0.0] - YYYY-MM-DD` 첫 공개 릴리스 항목(주요 기능·설치·보안·알려진 제한 사항).
- **`.github/ISSUE_TEMPLATE/` & `SECURITY.md`:**
  - `bug_report.yml`(Windows 버전, Pado 버전, 재현 단계, 로그), `feature_request.yml`, `config.yml`(빈 이슈 비활성화·토론 연결).
  - `SECURITY.md`: 취약점 비공개 제보 경로(GitHub Security Advisories) 및 지원 버전 정책(R5 결과와 통합).

### 5.2 데모 GIF 시나리오 (ROADMAP "출시 순서" 2번 — 15초)
- **해상도·테마:** 1280×720, Pado Ink, 15fps, 5MB 이하 최적화(GIF 또는 MP4+GIF).
- **장면 구성:**
  1. `0~3초`: 네이티브 창에서 작업 요청 입력 → "함께 돌리기(비교)"로 Claude Code + Codex를 각자 worktree에서 동시 실행(움직이는 파도 표시).
  2. `3~8초`: 두 에이전트 완료 → 비교 점수표(위험 신호·바뀐 파일·시간·토큰) 한눈에 비교.
  3. `8~12초`: 우세 후보 선택 → 멀티버퍼 검토에서 구역 확인 후 "원래 폴더로 가져오기".
  4. `12~15초`: 작업 관리자 또는 상태 표시(메모리 ~100MB, 프로세스 1개)와 Pado 로고로 마무리.

### 5.3 버전 번호 정책
- **SemVer 2.0.0** (`MAJOR.MINOR.PATCH`):
  - 공개 첫 릴리스: `1.0.0` (서명 전 사전 확인용 프리릴리스: `1.0.0-rc.1`).
  - 패치(`1.0.x`): 버그 수정·보안 패치·문구 수정.
  - 마이너(`1.x.0`): 하위 호환 기능 추가(JetBrains/Vim 키맵, 비교 후보별 테스트 등).
- **단일 원본:** 루트 `Cargo.toml`의 `[workspace.package] version = "1.0.0"`을 모든 크레이트가 `version.workspace = true`로 상속하고, `release.yml`이 태그(`v1.0.0`)와 `Cargo.toml` 버전 일치를 검증한 뒤 WiX MSI·`latest.json`에 주입한다.

### 5.4 출시 전 사람 체크리스트 (`docs/native-editor.md:2318-2325` 남은 6건)
`v1.0.0` 태그를 찍기 전 사용자가 직접 실행·확인해야 하는 필수 항목:
1. [ ] **한글 IME 조합:** 편집기·다중 커서·`Ctrl+P`·설정 검색·채팅·하단 터미널에서 자모 조합, 후보창 위치, 조합 중 `Enter`/`Esc`.
2. [ ] **실제 마우스 조작:** 패널 경계 끌기, 스크롤바 끌기, 멀티버퍼 휠·구역 단추, 제목줄 끌기·최대화·닫기.
3. [ ] **작업 브라우저 에이전트 커서:** 실제 마우스 이동 시 파란 에이전트 커서가 그려지지 않는지 확인.
4. [ ] **화면 읽기 검수(한·영, Ink·Paper):** 최소 창 크기(`1016×609`), DPI 125%·150%, 5단계 온보딩 넘침("아래에 더 있어요") 확인.
5. [ ] **시스템 확인 창(TaskDialog) 실제 승인:** 복사본 삭제·테스트 명령 저장·흐름 완화·저장 공간 정리 실제 클릭 동작.
6. [ ] **살아남는 터미널 강제 종료/절전 복구:** 창 강제 종료 또는 절전 복귀 후 기존 셸·스크롤백 재접속 확인.

---

## 6. 작업 분배표 및 진행 중인 R4·R5·R6a와의 겹침 관리

### 6.1 진행 중인 작업과의 파일 경계
- **R4 (오프라인 모드 `pado.network.offline`):** `crates/pado-core/src/offline.rs`(또는 설정 키), `crates/pado-native/src/ai/*`, `skillfetch.rs`, `workspace/agents.rs`. → **R3(자동 업데이트)가 `pado.network.offline`을 참조하므로 R3는 R4 완료 후 착수.**
- **R5 (보안 감사·강화):** `crates/pado-core/src/{gate,desktop}.rs`, `skillfetch.rs`, 보안 점검 문서. → **R8의 `SECURITY.md`·공개 전 점검은 R5 완료 후 최종 반영.**
- **R6a (충돌 기록·측정):** `workspace/board.rs`, `docs/work-board-test.md`, 측정 스크립트. → R1·R3·R7·R8과 파일 겹침 없음.

### 6.2 릴리스 작업 분배표 (단위 간 파일 겹침 0)

```mermaid
flowchart LR
  R7["R7: 레거시 제거·자산 이관 (첫 물결)"]
  R4["R4: 오프라인 모드 (진행 중)"]
  R5["R5: 보안 점검 (진행 중)"]
  R1["R1: WiX v5 MSI·release.yml (둘째 물결)"]
  R8["R8: 공개 문서·CHANGELOG·템플릿 (둘째 물결)"]
  R3["R3: 네이티브 자동 업데이터 (셋째 물결)"]
  SIGN["사용자: 공개 전환 → rc.1 → SignPath 신청·시크릿 등록"]

  R7 --> R1
  R7 --> R8
  R5 --> R8
  R1 --> R3
  R4 --> R3
  R1 --> SIGN
  R8 --> SIGN
  R3 --> SIGN
```

| 단위 | 물결 | 선행 | 건드릴 파일 목록 (단위 간 중복 없음) | 완료 기준 | 검증 명령 |
|---|---|---|---|---|---|
| **R7** | **첫 물결** | 없음 | • 이동: `src/themes/*` → `crates/pado-native/assets/themes/*`, `src-tauri/icons/icon.ico` → `crates/pado-native/assets/pado.ico`<br>• 삭제: `src/`, `src-tauri/`, `public/`, `index.html`, `vite.config.ts`, `tsconfig*.json`, `package-lock.json`<br>• 수정: `Cargo.toml`(`workspace.package.version` 도입·`exclude` 제거), `crates/*/Cargo.toml`(`version.workspace = true`), `crates/pado-native/src/theme.rs`, `package.json` | 레거시 완전 제거, `pado-native` 테마·아이콘 경로 정상 빌드, 전 크레이트 테스트 통과, `npm install` 없이 `npm run test:native` 통과 | `cargo +stable-x86_64-pc-windows-msvc test --release --workspace`<br>`npm run build && npm run test:native` |
| **R1** | 둘째 물결 | R7 | • 신규: `installer/pado.wxs`, `crates/pado-native/build.rs`, `.github/workflows/release.yml`<br>• 수정: `crates/pado-native/Cargo.toml`(`build-dependencies` 추가) | WiX v5로 `Pado-<ver>-x64.msi` 로컬·CI 빌드 성공, 사용자별 설치·시작 메뉴·컨텍스트 메뉴·PATH 등록·제거 시 `%LOCALAPPDATA%\Pado` 보존 확인, SignPath 조건부 서명 스텝 구비 | `cargo +stable-x86_64-pc-windows-msvc build --release -p pado-native`<br>`wix build installer/pado.wxs -arch x64 -d Version=1.0.0 -o dist/Pado-1.0.0-x64.msi` |
| **R8** | 둘째 물결 *(R1과 병렬, R5 후 최종 마감)* | R7, R5 | • 신규: `CHANGELOG.md`, `docs/code-signing-policy.md`, `.github/ISSUE_TEMPLATE/{bug_report,feature_request,config}.yml`, `SECURITY.md`, `docs/images/pado-native-*.png`(네이티브 스크린샷)<br>• 수정: `README.md`, `docs/features.md`, `THIRD_PARTY_NOTICES.md`, `CONTRIBUTING.md` | 레거시 언급·깨진 링크 0건, SignPath 정책 문서 완비, CHANGELOG v1.0.0 초안 및 데모 GIF 촬영 체크리스트 완료 | `git grep -n "src-tauri\|src/themes\|dev:legacy\|WebView2" README.md docs/features.md CONTRIBUTING.md` (0건 확인) |
| **R3** | 셋째 물결 | R1, R4 | • 신규: `crates/pado-core/src/updater.rs`, `crates/pado-native/src/workspace/updater.rs`<br>• 수정: `crates/pado-core/{Cargo.toml,src/lib.rs}`, `crates/pado-native/src/native_ui/settings.rs`, `crates/pado-native/src/settings_meta.rs`, `crates/pado-native/assets/i18n/{ko,en}.json`, `.github/workflows/release.yml`(매니페스트 서명·업로드 스텝 추가) | `minisign` 서명·SHA-256·호스트 허용 목록 검증 단위 테스트 통과, 오프라인 모드(`pado.network.offline`) 시 네트워크 호출 0건, 24시간 주기·수동 확인·동의 후 `msiexec` 실행 경로 테스트 통과 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml updater`<br>`npm run test:native` |

---

## 7. 열린 질문 (구현·공개 전 결정 필요)

1. **(정함, 2026-11-20: 개인 명의 → Azure Artifact Signing 제외. SignPath Foundation 1순위, 거절되면 개인이 받을 수 있는 유료 인증서 — Certum 오픈소스 개발자 인증서 또는 SSL.com IV + eSigner 중 신청 시점의 가격·절차를 비교해 고름) SignPath Foundation 거절 시 2순위 경로:** 현재 프로젝트가 한국 개인 명의인지 법인/단체 명의인지에 따라 Azure Artifact Signing(법인·단체만 지원) 사용 가능 여부가 갈린다. 개인 명의라면 2순위를 바로 SSL.com IV + eSigner로 둘지 확정 필요.
2. **SignPath 신청 시점과 v1.0.0-rc.1 공개:** SignPath는 공개 저장소와 이미 공개된 MSI 릴리스를 요구한다. `v1.0.0-rc.1`(미서명)을 먼저 공개해 SignPath 심사를 통과한 뒤 서명된 `v1.0.0`을 낼지, 아니면 `v1.0.0` 자체를 미서명으로 먼저 내고 `v1.0.1`부터 서명할지.
3. **LSP 서버 자동 설치(`src/lsp/servers.ts`):** R7에서 레거시 제거 시 앱 내 npm 기반 자동 설치기를 1.0에서는 제거하고 안내 문구로 둘지(본 계획 권장), 아니면 `pado-core`로 최소 이관할지.
4. **데모 GIF 녹화 담당:** 15초 데모 GIF는 실제 창에서 Claude Code + Codex 비교 장면을 녹화해야 하므로, R8 문서 작업 중 사용자가 직접 녹화해 `docs/images/`에 넣을지 확인 필요.
