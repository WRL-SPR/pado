# Pado 셋째 물결 세부 설계서: 다국어(W8) · 설정 및 첫 시작 안내(W9) · 실제 창 확인(W10)

- **작성일:** 2026-11-19
- **기준 문서:** `docs/competitive-plan.md` 4-1절 (둘째 물결 I2 통합 브랜치 위에서 **W8 → W9 → W10 순서대로** 실행)
- **원칙:** Orca·Cursor·Zed의 **아이디어만 참고**하고 문구·코드는 복사하지 않는다. 의존성 최소화(허용적 라이선스만), 자체 서버·텔레메트리 없음, ROADMAP의 "지킬 숫자"(전용 메모리 150MB 이하, 첫 화면 0.5초 이하, 기본 프로세스 1개) 준수.

---

## 1. 타 도구 조사 요약 (아이디어 참고 및 출처)

| 도구 | 참고한 설계 아이디어 | Pado 적용 방향 | 출처 URL |
|---|---|---|---|
| **Orca** | • 작업마다 독립 Git worktree + 전용 터미널 자동 할당<br>• 에이전트별 기본 모델·생각 깊이(reasoning/effort)·권한 모드(자동/수동 승인) 분리<br>• 작업 완료 OS 알림 + 백그라운드 워커 알림 소음 필터링(provenance 기반) | `에이전트 · 작업 공간` 설정 범주에 에이전트별 기본값·worktree 기본값·알림 필터를 통합. Pado의 검증 관문 정책과 충돌하지 않게 기본은 안전(읽기/확인 우선) 유지 | • [Orca ADE 소개/구조 (dev.to)](https://dev.to/)<br>• [Orca 설정/권한 개요 (openreplay.com)](https://openreplay.com/)<br>• [Orca CLI/알림 문서 (github.com)](https://github.com/) *(웹 검색 리다이렉트 출처; 구현 시 공식 공개 문서만 재확인)* |
| **Cursor** | • 설정을 주제별 페이지(General, Models, Tab, Rules, Features/Privacy)로 명확히 분리<br>• Tab 설정: 전역 켜기/끄기, 일시 중지(Snooze), 파일 확장자별 제외(`.md`, `.json` 등), 단어별 부분 수락(`Ctrl+→`)<br>• 규칙(프로젝트 `.cursor/rules` + 전역 사용자 규칙)과 첫 실행 시 VS Code 설정 가져오기 | `탭 완성 · AI 편집` 범주에 로컬 1순위 제공자·보조 제공자·파일 확장자 제외·부분 수락·수락률 표시 배치. 규칙은 기존 Pado 절차 라이브러리(`SKILL.md`/역할)와 연결 | • `https://cursor.com/docs/context/rules`<br>• `https://cursor.com/docs/tab/overview`<br>• `https://cursor.com/docs` |
| **Zed** | • GUI Settings Editor와 단일 `settings.json`이 같은 원본을 바라보는 양방향 구조(기본값 → 사용자 → 프로젝트 계층)<br>• 설정 UI 상단 실시간 검색 + `settings.json` 바로 열기<br>• 키맵 프리셋(`base_keymap`: VS Code/JetBrains/Vim 등)<br>• 첫 실행 환영 화면(`zed: open onboarding`: 테마·키맵·가져오기·AI 연결) 및 언제든 다시 열기<br>• **다국어 현황:** 공식 UI는 영어 중심이며 내장 i18n은 커뮤니티 논의 단계 | Pado 설정 UI와 `settings.json` 단일 원본화 + 실시간 검색 도입. 첫 실행 안내를 언제든 다시 열 수 있는 네이티브 화면으로 구성. **한국어 우선 + 영어 1차 공식 지원**을 Zed 대비 명확한 차별점으로 확보 | • `https://zed.dev/docs/configuring-zed`<br>• `https://zed.dev/docs/key-bindings`<br>• `https://zed.dev/docs/getting-started` |

---

## 2. 현재 Pado 상태 점검 (코드 기준)

### 2.1 네이티브 설정 구조 및 저장 이원화
- **화면 구조 (`crates/pado-native/src/native_ui.rs:3319-3733`, 통합 브랜치 `WRL-SPR/w1-foundation` 기준 `native_ui/settings.rs`):**
  - 좌측 5개 탭: `일반(0)`(테마·기본 셸), `편집기(4)`(글꼴 크기·줄 간격·탭 크기·스페이스 들여쓰기·줄 번호·커서 줄 Git Blame), `AI · 편집(1)`(줄 안 제안 주소·지시 편집 주소/모델·테스트 명령), `작업 · 검증(2)`(자동 커밋·다음 일 자동·교차 검토·브라우저 관문 정책), `저장 공간(3)`(디스크 용량·폴더별 worktree 복사본) + 하단 `settings.json 열기`.
  - **부족한 점:** 설정 검색 없음, 에이전트별 기본값·알림·키맵·언어·탭 완성 파일 제외·터미널 유지 설정이 분산되거나 미노출, `workspace/settings.rs`에 흩어진 항목들이 `state.json`(`appstate.rs`)과 `settings.json`(`theme.rs`)으로 이원화됨.
- **기존 `settings.json` 키 (`crates/pado-native/src/theme.rs:96-155` 및 레거시 `src/editor/settings.ts:17-96`):**
  - 네이티브가 현재 읽고 쓰는 키: `workbench.colorTheme`, `editor.fontSize`, `editor.lineHeight`, `editor.tabSize`, `editor.insertSpaces`, `editor.lineNumbers`, `pado.editor.lineBlame`.
  - 레거시 `src/editor/settings.ts`의 `pado.*` 키 13종: `pado.task.defaultMode`, `pado.task.separateCopy`, `pado.review.showImpact`, `pado.review.inlineInEditor`, `pado.editor.lineBlame`, `pado.appearance.colorLogos`, `pado.setup.done`, `pado.browser.enabled`, `pado.github.enabled`, `pado.github.write`, `pado.memory.enabled`, `pado.docs.enabled`, `pado.codemap.enabled`.

### 2.2 레거시 첫 실행 안내 및 설정 가져오기
- **`src/onboarding/Onboarding.tsx` (489줄):** 인트로(로고 애니메이션) → 5단계(`theme`, `keys`, `import`, `agents`, `start`), 완료 시 `pado.setup.done = true` 저장, `Esc`로 건너뛰기, `Enter`로 다음 단계.
- **`src/onboarding/importers.ts` (162줄):** `%APPDATA%` 아래 VS Code 계열 9종(`VS Code`, `VS Code Insiders`, `Cursor`, `Windsurf`, `Antigravity`, `Kiro`, `Trae`, `VSCodium`, `Positron`)의 `User/settings.json`(JSONC 주석·후행 쉼표 지원) 파싱, 비호환 키(`workbench.*Theme`, `window.*`, `update.*`, `telemetry.*`, 타사 AI 키) 제외 후 가져오기. JetBrains·Zed는 감지하되 형식 미지원 안내. 네이티브에서는 확장을 실행하지 않으므로 **편집기 설정 가져오기만** Rust(`pado-core`)로 이식한다.

### 2.3 하드코딩 한국어 문자열 분포 (실측)
주석(`//`)을 제외한 한국어(`[\uAC00-\uD7A3]`) 포함 줄 수 (`WRL-SPR/w1-foundation` 분할 파일 기준):

| 파일 (`crates/pado-native/src/...`) | 한국어 줄 수 | 우선순위 | 파일 (`crates/pado-native/src/...`) | 한국어 줄 수 | 우선순위 |
|---|---:|---|---|---:|---|
| `native_ui/agents.rs` | 141 | 3단계 | `workspace/review.rs` | 26 | 4단계 |
| `native_ui/mod.rs` | 131 | 2단계 | `acp.rs` | 24 | 4단계 |
| `workspace/mod.rs` | 122 | 4단계 | `chartview.rs` | 22 | 3단계 |
| `native_ui/settings.rs` | 121 | 3단계 | `git_info.rs` | 15 | 4단계 |
| `native_ui/tasks.rs` | 120 | 3단계 | `native_ui/review.rs` | 14 | 3단계 |
| `main.rs` | 102 | 2단계 | `search.rs` | 14 | 2단계 |
| `workspace/tasks.rs` | 94 | 4단계 | `terminal.rs` | 14 | 3단계 |
| `workspace/agents.rs` | 62 | 4단계 | `ui.rs` | 10 | 2단계 |
| `workspace/board.rs` | 62 | 4단계 | `native_ui/rail.rs` | 8 | 2단계 |
| `native_ui/board.rs` | 58 | 3단계 | `theme.rs` / `workspace/settings.rs` | 각 3 | 4단계 |
| `skillfetch.rs` | 33 | 4단계 | `finder.rs` / `cli.rs` | 2 / 1 | 2단계 |
| `ai.rs` | 31 | 4단계 | `md.rs`, `multibuffer.rs`, `layout.rs` | 0 *(I2 후 증가)* | 3단계 |
| `native_ui/dialogs.rs` | 26 | 2단계 | **합계 (`pado-native`)** | **1,259줄** | — |

> **참고 (공용 크레이트 경계):** `pado-core`·`pado-board`·`pado-editor`·`pado-index`·`pado-lsp`에도 오류·판정 메시지 884줄이 있다. W8에서는 **`pado-native` UI 전체(1,259줄 + I2 신규분)**를 100% 카탈로그화하고, 공용 크레이트가 반환하는 핵심 사용자 노출 문구(작업판 판정 사유·관문 카드 제목·저장 공간 항목명)는 경량 메시지 코드/어댑터로 영문 매핑한다. 내부 개발 오류 문자열 전체 이전은 후속 과제로 분리한다.

---

## 3. W8 세부 설계: 다국어(i18n) 기반과 문자열 이전

### 3.1 카탈로그 형식 및 의존성 결정
- **결정: 외부 i18n 크레이트 없이 자체 경량 모듈(`crates/pado-native/src/i18n.rs`) + 내장 JSON 카탈로그.**
  - **이유:** `fluent`·`rust-i18n` 등은 파서·프로시저 매크로 추가로 컴파일 시간과 바이너리 크기를 늘린다. Pado는 이미 `serde_json`을 의존하며, 1차 대상이 한국어(`ko`)·영어(`en`) 두 언어이므로 `include_str!`로 내장한 평면 JSON(`BTreeMap<String, String>`)이 가장 가볍고(메모리 ~150KB, 시작 시간 +1ms 미만) 테스트 검증이 단순하다.
- **파일 위치:**
  - `crates/pado-native/assets/i18n/ko.json` (기준 원본)
  - `crates/pado-native/assets/i18n/en.json` (1차 영어)

### 3.2 키 이름 규칙
- 형식: `<영역>.<하위구획>.<역할>` (소문자 ASCII, 점 구분, 스네이크케이스).
- 역할 접미사 표준: `.title`, `.label`, `.desc`, `.placeholder`, `.tip`, `.btn`, `.empty`, `.err`, `.status`.
- 예시:
  - `rail.chart.tip` → `"해도 · 코드 구조 지도"` / `"Chart · Code structure map"`
  - `settings.editor.font_size.label` → `"글꼴 크기"` / `"Font size"`
  - `board.item.waiting.one` / `board.item.waiting.other`
  - `dialog.storage_clean.title` → `"저장 공간 정리"` / `"Clean storage"`

### 3.3 언어 감지 및 라이브 전환
- **설정 키:** `settings.json`의 `pado.ui.language`: `"auto"`(기본) | `"ko"` | `"en"`.
- **Windows 표시 언어 감지 (`auto`일 때):** Win32 `GetUserDefaultUILanguage()` 호출(`kernel32.dll`, 추가 크레이트 불필요). 주 언어 ID(`lang_id & 0x3ff`)가 `0x12`(Korean)이면 `Lang::Ko`, 그 외는 `Lang::En`.
- **라이브 전환:** `static LANG: AtomicU8`에 현재 언어 보관. 설정·온보딩에서 변경 시 `settings.json`에 저장하고 `LANG.store(...)` + GPUI `cx.notify()`로 앱 재시작 없이 즉시 전체 UI 갱신.
- **API:**
  - `i18n::t(key: &str) -> &'static str` (현재 언어 카탈로그 조회 → 없으면 `ko` 폴백 → 그래도 없으면 키 문자열 반환 + `debug_assert!`)
  - `i18n::tf(key: &str, args: &[(&str, &str)]) -> String` (`{name}` 플레이스홀더 치환)
  - `i18n::tf_plural(base_key: &str, n: usize, args: &[(&str, &str)]) -> String` (영어: `n == 1`이면 `.one`, 아니면 `.other`; 한국어: `.other` 우선)

### 3.4 날짜·숫자·용량 형식 (`i18n::fmt`)
- **숫자:** 천 단위 쉼표(`1,234`), 퍼센트(`54.5%`).
- **용량:** 기존 `size_text(bytes)`를 `i18n::fmt::bytes(bytes)`로 통합(`B`, `KB`, `MB`, `GB`).
- **상대 시간:** `"방금"` / `"just now"`, `"{n}분 전"` / `"{n}m ago"`, `"{n}시간 전"` / `"{n}h ago"`.
- **날짜:** `YYYY-MM-DD` 기본(정렬·로그 일관성), UI 표기는 `ko` `"11월 19일"`, `en` `"Nov 19"`.

### 3.5 빠진 키·정합성 자동 검사 테스트
`crates/pado-native/src/i18n.rs`의 `#[cfg(test)]`에 4종 검증을 필수로 넣는다:
1. **키 집합 대칭 검사:** `ko.json`과 `en.json`의 키 집합이 100% 일치하고 빈 값이 없는지 검사.
2. **플레이스홀더 일치 검사:** 같은 키의 `ko`·`en` 문자열에서 `{...}` 변수 집합이 동일한지 검사.
3. **소스 정적 스캔 검사:** `crates/pado-native/src/**/*.rs`에서 `i18n::t("...")`·`i18n::tf("...")`·`i18n::tf_plural("...")`의 리터럴 키를 추출해 `ko.json` 존재 여부 검증(오타·누락 키 컴파일/테스트 단계에서 즉시 차단).
4. **버튼/배지 길이 팽창 경고:** `*.btn`, `*.tab`, `*.badge` 키의 영어 문자열이 36자를 넘지 않는지 검사해 UI 깨짐을 사전 예방.

### 3.6 에이전트 안내문 처리 규칙
- **구조화 프로토콜 토큰 호환:** 작업판 완료 파서(`pado-board`)가 `결과:` / `Result:`, `막힘:` / `Blocked:` 양쪽을 모두 인식하도록 확장(기존 한국어 작업판과 100% 하위 호환).
- **프롬프트 본문 언어:** 에이전트에게 보내는 출발 묶음·파일 바뀜 알림(M4)·최근 행동 문맥(M5)의 설명 문구는 현재 UI 언어(`ko`/`en`)를 따르되, `[Pado ...]` 경계 태그와 JSON/경로 형식은 언어에 무관하게 고정한다.

### 3.7 파일별 이전 순서
1. **1단계(기반):** `i18n.rs`, `assets/i18n/{ko,en}.json`, `theme.rs`(언어 설정 로드/저장), 4종 정합성 테스트.
2. **2단계(껍데기·공통):** `native_ui/{rail,dialogs,mod}.rs`, `main.rs`, `ui.rs`, `finder.rs`, `search.rs`, `cli.rs`.
3. **3단계(핵심 패널):** `native_ui/{settings,tasks,board,review,multibuffer,agents}.rs`, `chartview.rs`, `terminal.rs`.
4. **4단계(워크스페이스·도구):** `workspace/{mod,tasks,board,review,agents,settings}.rs`, `ai/*`, `acp.rs`, `git_info.rs`, `skillfetch.rs`.

### 3.8 영어 번역 품질 확인 방법
1. **용어집(Glossary) 고정:** 작업=`Task`, 작업판=`Work Board`, 해도=`Chart`, 변경 검토=`Review`, 검증 관문=`Verification Gate`, 작업 복사본=`Worktree Copy`, 차례=`Turn`, 줄 안 제안=`Inline Completion`, 지시 편집=`Inline Edit`, 기억=`Memory`, 절차 라이브러리=`Procedure Library`, 먹빛/종이=`Pado Ink` / `Pado Paper`.
2. **어조 일관성:** 한국어는 기존 해요체 유지, 영어는 간결한 명령형·현재형 UI 문구(Zed/VS Code 수준의 짧은 라벨 + 1줄 설명).
3. **시각 검수:** W10에서 영어 모드 전 화면 스크린샷을 찍어 잘림·줄바꿈·버튼 넘침을 실물 확인.

---

## 4. W9 세부 설계: 설정 화면 개편과 첫 시작 안내

### 4.1 `settings.json` 단일 원본화 및 설정 키 정리
- **원칙 (Zed 방식):** 사용자가 바꾸는 모든 영구 설정은 `%LOCALAPPDATA%\Pado\settings.json` 하나에 저장하고 UI와 양방향 동기화한다. `state.json`(`appstate.rs`)은 창/패널 너비·열린 탭·최근 선택 상태 등 런타임 배치 전용으로 한정한다.
- **신규/통합 설정 키 (`pado.*`):**
  - `pado.ui.language`: `"auto" | "ko" | "en"`
  - `pado.editor.keymap`: `"vscode"` (기본; `"jetbrains"`, `"vim"`은 준비 중 표시)
  - `pado.setup.done`: `bool` (기본 `false`)
  - `pado.ai.tab.provider`: `"off" | "llama_fim" | "sweep_next_edit" | "zeta" | "openai_fim"`
  - `pado.ai.tab.url`, `pado.ai.tab.fallbackProvider`, `pado.ai.tab.copilotPath`, `pado.ai.tab.excludeGlobs` (기본 `[".env*", "*.pem", "*.key", "*.md"]`)
  - `pado.ai.edit.url`, `pado.ai.edit.model`
  - `pado.agents.defaults`: `{ "<agent>": { "model": "...", "effort": "...", "mode": "..." } }`
  - `pado.context.recentActivity`: `bool` (기본 `true`), `pado.context.fileNotify`: `bool` (기본 `true`)
  - `pado.terminal.shell`: `string`, `pado.terminal.persistDaemon`: `bool` (기본 `false`)
  - `pado.notifications.taskDone`: `bool` (기본 `true`), `pado.notifications.gateAsk`: `bool` (기본 `true`), `pado.notifications.backgroundWorkers`: `bool` (기본 `false`)
- **기존 값 마이그레이션:** 기존 `appstate.rs`에 저장돼 있던 AI URL·셸·기본 에이전트 값은 첫 로드 시 `settings.json`에 값이 없을 때만 1회 읽어 이관한다.

### 4.2 설정 범주 트리 (현재 항목 → 새 위치 매핑)

| 새 범주 (7개) | 포함 항목 | 현재 위치 → 변경 사항 |
|---|---|---|
| **1. 일반 (`general`)** | 언어(`auto`/`ko`/`en`), 테마(Ink/Paper/시스템), 알림(작업 완료·관문·백그라운드 워커 필터), **처음 시작 안내 다시 열기** | 기존 `일반`의 테마 유지 + 언어·알림·온보딩 재실행 신설 |
| **2. 편집기 (`editor`)** | 글꼴 크기, 줄 간격, 탭 크기, 스페이스 들여쓰기, 줄 번호, 커서 줄 Git Blame, **키맵 프리셋**, 편집기 기본값 복원 | 기존 `편집기` 유지 + 키맵 프리셋 추가 |
| **3. 탭 완성 · AI 편집 (`ai`)** | 1단계 로컬 탭 완성 제공자(실행 중 서버 감지 버튼 포함), 보조 제공자(Copilot LSP 경로/원격), 파일 확장자 제외, 2단계 제안 단축키(`Alt+\`), 지시 편집 주소·모델, 제공자별 로컬 수락률 | 기존 `AI · 편집`에서 테스트 명령을 `검증 · 규칙`으로 이동하고 M1 탭 완성 옵션 통합 |
| **4. 에이전트 · 작업 공간 (`workspace`)** | 에이전트별 기본 모델·생각 깊이·실행 모드, 기본 worktree 복사본(`separateCopy`), 포트·의존성 정션 격리, 최근 행동 문맥 자동 첨부(M5), 파일 바뀜 알림(M4) | 기존 작업 화면/프로필에 흩어져 있던 기본값과 M4/M5/D2 옵션 집결 |
| **5. 검증 · 규칙 (`verify`)** | 폴더별 테스트 명령, 끝나면 자동 커밋, 다음 일 자동 넘기기, 교차 검토자, 브라우저/데스크톱 검증 관문 정책, 절차 라이브러리·역할 바로가기 | 기존 `작업 · 검증` + `AI · 편집`의 테스트 명령 통합 |
| **6. 터미널 (`terminal`)** | 기본 셸(PowerShell 7/Windows PowerShell/cmd/Git Bash), 살아남는 터미널 세션(`--pty-daemon`, 기본 꺼짐) + 백그라운드 터미널 모두 종료 | 기존 `일반`의 기본 셸 이동 + M3 데몬 제어 추가 |
| **7. 저장 공간 · 개인정보 (`storage`)** | 디스크 용량 측정/정리, 폴더별 worktree 복사본 살펴보기/정리, 로컬 전용·텔레메트리 없음 안내 + 하단 고정 `settings.json 열기` | 기존 `저장 공간` 유지 + 개인정보/로컬 원칙 명시 추가 |

### 4.3 설정 실시간 검색 설계
- **메타데이터 레지스트리 (`crates/pado-native/src/settings_meta.rs` 신규):**
  - 모든 설정 항목을 정적 슬라이스 `&[SettingMeta]`에 등록: `{ id, category, json_key, label_key, desc_key, aliases: &[&str] }`.
  - `aliases`에 한/영 동의어 포함(예: `"font"`/`"폰트"`, `"worktree"`/`"복사본"`, `"tab"`/`"자동완성"`, `"copilot"`/`"코파일럿"`).
- **검색 동작:** 설정 화면 최상단에 검색창(`Ctrl+F` 포커스). 검색어가 비어 있으면 7개 범주 트리 표시, 검색어가 있으면 대소문자 무시 부분 일치로 `json_key`·현재 언어 라벨/설명·영문 라벨·`aliases`를 즉시 필터링해 일치 항목만 범주 배지와 함께 렌더.

### 4.4 첫 실행 안내 (7단계 네이티브 온보딩)
- **진입·종료·재실행:**
  - `settings.json`에서 `pado.setup.done != true`이면 창 시작 시 전체 오버레이(또는 중앙 카드)로 표시. `Esc` 또는 **"건너뛰기"** 클릭 시 즉시 닫고 `pado.setup.done = true` 기록.
  - 설정 → 일반 → **"처음 시작 안내 다시 열기"**로 언제든 재진입(재진입 시 현재 설정값이 미리 선택된 상태로 열림).
- **7단계 흐름:**
  1. **언어 (Language):** 한국어 / English 카드 선택 → 누르는 즉시 온보딩 문구 언어 전환.
  2. **테마 (Theme):** Pado Ink / Pado Paper / 시스템 따라가기(작은 코드 미리보기 블록 포함, 즉시 창 테마 반영).
  3. **키맵 (Keymap):** VS Code(기본 선택) + Pado 핵심 단축키 6개 요약(`Ctrl+P`, `Ctrl+L`, `Ctrl+Shift+L`, `Alt+\`, `Ctrl+` `, `Ctrl+,`), JetBrains·Vim은 "준비 중" 비활성 카드.
  4. **다른 편집기 설정 가져오기 (Import):** `pado-core::import`(신규, 레거시 `importers.ts` Rust 이식)가 `%APPDATA%`에서 VS Code 계열 9종을 백그라운드 스캔 → 발견된 편집기 선택 → 네이티브 지원 편집기 키(`editor.fontSize`, `editor.lineHeight`, `editor.tabSize`, `editor.insertSpaces`, `editor.lineNumbers`)만 미리보기 후 1클릭 가져오기. 확장 미지원 사유("가벼움을 위해 내장 기능 사용") 명시.
  5. **에이전트 연결 (Agents):** `pado_core::agent::on_path`로 `claude`, `codex`, `agy`, `opencode` 병렬 감지 → 상태 배지(준비됨 / 설치 필요) + 설치/로그인 명령 복사 또는 하단 터미널에서 바로 실행.
  6. **탭 완성 제공자 (Tab Completion):** `127.0.0.1`의 실행 중 로컬 서버 3곳(Ollama `11434`, LM Studio `1234`, llama.cpp `8080`)을 300ms 타임아웃으로 프로브 → 감지되면 원클릭 선택, 미감지 시 모델 추천 안내(GPU 8GB+: Zeta 2.1, 일반 GPU: Qwen2.5-Coder/Sweep 1.5B, CPU만: 0.5B 또는 보조 제공자) + 실행 명령 복사, 또는 **"나중에 설정"**(기본 꺼짐 유지).
  7. **끝 (Start):** **"폴더 열기"** / **"빈 화면으로 시작하기"** 버튼 + 완료.

### 4.5 첫 실행 안내 화면 문구 초안 (한국어 · 영어)

| 단계 | 한국어 (ko) | 영어 (en) |
|---|---|---|
| 공통 하단 | `건너뛰기 (Esc)` · `이전` · `다음 (Enter)` · `Pado 시작하기` | `Skip (Esc)` · `Back` · `Next (Enter)` · `Start Pado` |
| 1. 언어 | **어떤 언어로 쓸까요?** / 언제든 설정에서 바꿀 수 있어요. | **Choose your language** / You can change this anytime in Settings. |
| 2. 테마 | **어떤 색으로 시작할까요?** / `Pado Ink` (먹빛 어두움) · `Pado Paper` (아이보리 밝음) · `시스템 따라가기` | **Pick a theme** / `Pado Ink` (Dark ink) · `Pado Paper` (Light ivory) · `Follow system` |
| 3. 키맵 | **단축키를 확인하세요** / VS Code 방식이 기본이에요. Pado 전용 키만 익히면 바로 쓸 수 있어요. | **Review your keymap** / VS Code bindings are active by default. Learn a few Pado shortcuts to get started. |
| 4. 가져오기 | **쓰던 편집기에서 가져올까요?** / 이 컴퓨터에서 찾은 VS Code 계열 편집기의 편집기 설정을 가져와요. | **Import from another editor?** / Bring editor settings from VS Code-based editors found on this PC. |
| 5. 에이전트 | **어떤 AI 에이전트와 함께할까요?** / 이미 쓰는 구독의 공식 CLI를 연결해요. Pado는 비밀번호나 키를 저장하지 않아요. | **Connect your AI agents** / Pado runs each vendor's official CLI using your existing subscription—no credentials stored by Pado. |
| 6. 탭 완성 | **탭 자동완성을 연결할까요?** / 실행 중인 로컬 서버를 찾았어요. 로컬 모델을 우선 쓰고, 원하면 보조 제공자를 덧붙일 수 있어요. | **Set up tab completion** / Local models come first with no usage cap. Connect a running local server or set this up later. |
| 7. 끝 | **준비가 끝났어요** / 폴더를 열면 해도(코드 지도)를 만들고 바로 작업을 시작할 수 있어요. | **You're all set** / Open a folder to build the code chart and start working with agents. |

---

## 5. W10 세부 설계: 실제 창 확인 절차서

### 5.1 자동화 가능한 확인 (스크립트 · CLI)
모든 시험은 **격리된 임시 `LOCALAPPDATA`**(`$env:TEMP\pado-w10-data`)로 실행해 사용자의 실제 Pado 데이터를 건드리지 않는다.

1. **릴리스 빌드 및 전체 자동 테스트:**
   ```powershell
   cargo +stable-x86_64-pc-windows-msvc test --release --workspace
   npm run build
   npm run test:native
   ```
2. **헤드리스 런타임 검증 (`--verify-native`):**
   ```powershell
   $exe = Join-Path $env:LOCALAPPDATA "pado-native-target\release\pado-native.exe"
   & $exe --verify-native "C:\Users\user\orca\pado"
   ```
3. **가벼움 측정 (`scripts/measure-native.ps1`):**
   - 대상 1: 작은 테스트 Git 저장소(기준선 — **150MB 이하, 0.5초 이하, 프로세스 1개** 확인).
   - 대상 2: 이 저장소(`pado`) 및 공개 저장소 1개(예: `ripgrep` 또는 `zod`).
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\measure-native.ps1 -Exe $exe -Folder "<repo>" -Data "$env:TEMP\pado-w10-data" -Runs 3
   ```
4. **화면별 스크린샷 자동 캡처 (한국어 · 영어 각 1세트):**
   - PowerShell(`PrintWindow` + `PostMessageW`) 스크립트로 격리 데이터 폴더에 `settings.json`(`pado.ui.language = "ko"` / `"en"`)을 번갈아 두고 7개 화면 캡처:
     1. 첫 실행 안내 (`pado.setup.done = false`)
     2. 편집기 + 파일 트리 + 탭
     3. 설정 화면 + 검색어 입력 결과
     4. 작업판 + 검증 보고서
     5. 멀티버퍼 검토 화면
     6. 해도(그래프) + 하단 터미널
     7. 에이전트 연결 화면
   - 캡처 이미지는 임시 확인 폴더(또는 `docs/images/w10/` 등 별도 결정 위치)에 저장하고 커밋 여부 확인.
5. **핵심 통합 시나리오 검증:**
   - **병렬 + 파일 바뀜 알림 + 멀티버퍼 + 보고서 점프 + Space 정리:** 임시 Git 폴더에서 에이전트 2개 동시 작업 → 파일 바뀜 알림 첨부 로그 확인 → 멀티버퍼 검토 열기·hunk 되돌리기 → 검증 보고서 지적 클릭 이동 → 작업 삭제 후 worktree·터미널 정리 확인.
   - **탭 완성 지연(로컬 서버 가동 시):** `127.0.0.1:8080` 로컬 모델 연결 후 1줄/여러 줄 제안 응답 시간 및 수락률 카운터 증가 확인.
   - **재시작 복구:** 열린 탭·패널 너비·선택 뷰 저장 후 종료·재실행 시 복원 확인(`--pty-daemon` 켠 상태에서 터미널 재접속 포함).
6. **기록 반영:** 위 측정값·통과/실패 표·스크린샷 경로·발견 이슈를 `docs/native-editor.md` 하단에 날짜와 함께 추가.

### 5.2 사람이 직접 수행해야 하는 체크리스트
자동 입력(`PostMessageW`)이나 헤드리스 검증으로 대체할 수 없는 항목은 `docs/native-editor.md`에 체크리스트로 별도 분리한다:

- [ ] **한글 IME 조합 입력:** 편집기 본문, 다중 커서, 파일 찾기(`Ctrl+P`), 설정 검색창, 채팅 입력창, 하단 터미널에서 자모 조합 중 글자 깨짐·커서 튐·후보창 위치·조합 중 `Enter`/`Esc` 동작 확인
- [ ] **실제 마우스 조작:** 탐색기/작업 패널 경계 드래그 리사이즈, 편집기 스크롤바 드래그, 멀티버퍼 휠 스크롤 및 hunk 버튼 클릭, 커스텀 제목줄 창 끌기·최대화·닫기
- [ ] **브라우저 에이전트 커서 구분:** 작업 브라우저에서 실제 마우스를 움직일 때 파란 에이전트 커서가 그려지지 않는지 확인
- [ ] **한국어·영어 화면 읽기 검수:** 모든 화면(Pado Ink / Pado Paper 양쪽)에서 영어 번역이 어색하거나 버튼·탭·배지 텍스트가 잘리지 않는지, 최소 창 크기(`1016×609`) 및 Windows DPI 125%/150% 배율에서 레이아웃 깨짐이 없는지 확인
- [ ] **시스템 확인 창 승인 경로:** 테스트 명령 저장, 흐름 규칙 완화, 저장 공간 정리의 Windows 확인 창에서 실제 "승인" 클릭 후 정상 동작 확인

---

## 6. 단위별 수정 파일 목록 · 완료 기준 · 검증 명령

> W8 → W9 → W10은 모두 통합 브랜치(I2) 위에서 **순차 실행**한다.

| 단위 | 선행 | 수정·신규 파일 목록 | 완료 기준 | 검증 명령 |
|---|---|---|---|---|
| **W8** | I2 | • 신규: `crates/pado-native/src/i18n.rs`, `crates/pado-native/assets/i18n/ko.json`, `crates/pado-native/assets/i18n/en.json`<br>• 수정: `crates/pado-native/src/main.rs`, `theme.rs`, `ui.rs`, `finder.rs`, `search.rs`, `cli.rs`, `chartview.rs`, `terminal.rs`, `acp.rs`, `git_info.rs`, `skillfetch.rs`, `ai/*`, `native_ui/*`, `workspace/*`, `crates/pado-board/src/rules.rs`(영문 `Result:`/`Blocked:` 호환 파싱) | • `ko.json`·`en.json` 키/플레이스홀더 100% 일치, 정적 스캔 누락 키 0<br>• `pado-native` UI 하드코딩 한국어 이전 완료, `ko`↔`en` 라이브 전환 동작<br>• 메모리·시작 시간 회귀 없음 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-native/Cargo.toml i18n`<br>`cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-board/Cargo.toml`<br>`npm run test:native` |
| **W9** | W8 | • 신규: `crates/pado-core/src/import.rs`, `crates/pado-native/src/settings_meta.rs`, `crates/pado-native/src/native_ui/onboarding.rs`, `crates/pado-native/src/workspace/onboarding.rs`<br>• 수정: `crates/pado-core/src/lib.rs`, `crates/pado-native/src/theme.rs`, `native_ui/settings.rs`, `native_ui/mod.rs`, `workspace/settings.rs`, `workspace/mod.rs`, `main.rs`, `assets/i18n/{ko,en}.json` | • 7개 범주 설정 UI + `settings.json` 단일 원본 양방향 동기화 + 실시간 검색(한/영/키/동의어) 동작<br>• 7단계 첫 실행 안내 완주 시 언어·테마·키맵·가져오기·에이전트·탭 완성 제공자 저장 및 설정에서 재실행 가능<br>• 새 문자열 100% W8 카탈로그 경유, `pado-core::import` JSONC·필터 단위 테스트 통과 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml import`<br>`cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-native/Cargo.toml`<br>`npm run test:native` |
| **W10** | W9 | • 수정: `docs/native-editor.md`(확인 기록·측정값·스크린샷 경로·사람 체크리스트·이슈 목록 추가)<br>• *(선택)* W10 중 발견된 단순 UI/문구 결함은 별도 수정 커밋 또는 이슈 목록으로 분리 | • 전 크레이트 테스트 + `--verify-native` + `measure-native.ps1` 통과(150MB/0.5초/1프로세스 기준 확인)<br>• 한/영 7개 화면 스크린샷·핵심 통합 시나리오 결과·사람 체크리스트가 `docs/native-editor.md`에 기록됨 | `cargo +stable-x86_64-pc-windows-msvc test --release --workspace`<br>`npm run build && npm run test:native`<br>`powershell -ExecutionPolicy Bypass -File scripts\measure-native.ps1 -Exe <exe> -Folder <repo> -Data <tmp>` |

---

## 7. 열린 질문 (W8·W9 착수 전 결정 필요)

> **결정 (2026-11-19):** 1 → 화면에 보이는 관문·판정 문구만 네이티브에서 매핑, 나머지 core 문구는 한국어 유지. 2 → `settings.json`으로 1회 복사, `state.json`의 옛 키는 지우지 않음(레거시 Tauri 호환). 3 → W9에는 설정 키와 앱 안 배지만, OS 토스트는 별도 단위. 4 → 스크린샷은 임시 폴더에 두고 대표 2~3장만 `docs/images/`에 추가. 추가 결정: W6의 `pado.agent.recentContext`(최근 행동 문맥을 에이전트에 보냄)는 첫 실행 안내에서 사용자가 고르게 하고(설명: 외부 제공자에게 전송됨, 비밀값은 가림), 안내를 건너뛴 기존 사용자는 현재 값 유지.

1. **공용 크레이트(`pado-core`, `pado-board`) 오류·판정 문구 884줄의 영어화 범위:** W8에서는 네이티브에 노출되는 핵심 판정·관문 문구만 어댑터 매핑하고 나머지는 한국어 유지할지, 아니면 `pado-core`/`pado-board`에도 경량 로케일 인자를 내려보낼지.
2. **설정 `settings.json` 단일화 시 기존 `state.json` 호환:** `appstate.rs`에 이미 저장된 AI URL·기본 셸을 `settings.json`으로 1회 복사한 뒤 `state.json`의 옛 키를 유지(레거시 Tauri 호환)할지 지울지.
3. **OS 작업 완료 알림(Orca 참고) 구현 방식:** Windows Toast 알림(`winrt`/`windows` 크레이트)을 W9에 바로 넣을지, 의존성 최소화를 위해 W9에는 설정 키·인앱 배지만 두고 OS 토스트는 별도 단위로 뺄지.
4. **W10 스크린샷 보관 위치:** 확인용 스크린샷을 저장소에 넣지 않고 임시 폴더 경로만 `docs/native-editor.md`에 남길지, 대표 2~3장만 `docs/images/`에 추가할지.
