# Pado 경쟁력 강화 구현 계획서

- **작성일:** 2026-11-19
- **대상 저장소:** `C:\Users\user\orca\pado` (Windows·한국어 우선, GPL-3.0-or-later)
- **원칙:** 다른 도구(Orca, Herdr, Zed, Cursor, Windsurf, jcode)의 **아이디어만 참고**하고 Pado가 직접 구현한다. 타 제품 번들·다운로드·의존 금지(허용적 라이선스 라이브러리만 부품으로 사용), Zed 등 GPL/AGPL 코드 복사 금지, 자체 서버·텔레메트리 없음.

---

## 1. 현재 구현 상태 및 문서-코드 차이

### 1.1 크레이트별 구현 현황 (코드 기준)

| 영역 | 크레이트 / 주요 파일 | 현재 상태 |
|---|---|---|
| 네이티브 UI 셸 | `crates/pado-native/src/main.rs` (2,752줄), `workspace.rs` (5,271줄), `native_ui.rs` (4,393줄) | GPUI 0.2.2 기반 기본 진입점. 편집기·파일 트리·탭·검색·작업/세션 보드·작업판·해도·변경 검토·기억·에이전트 연결·설정·터미널 패널 동작. 3개 거대 파일에 총 12,416줄 집중. |
| 줄 안 제안·지시 편집 | `crates/pado-native/src/ai.rs` (444줄), `main.rs:653,1035-1123` | `llama.cpp` `/infill` HTTP JSON 단일 형식만 지원(한 줄 + 빈 줄 최대 6줄 `MULTI_LINES`). `pado-index` 문맥(`CONTEXT_CHARS = 3000`), 최근 편집 diff(`changed_lines`), 미저장 다른 탭 최대 4개(`ai_held`) 반영. 350ms 디바운스 후 블로킹 HTTP 스레드 호출. Next-Edit·Copilot LSP·부분 수락 없음. |
| 편집기 코어 | `crates/pado-editor/src/` (`buffer.rs`, `cursors.rs`, `edit.rs`, `files.rs`, `search.rs`, `syntax.rs`, `workspace.rs`) | `ropey` + `tree-sitter` 증분 파싱, 다중 커서, 들여쓰기·괄호 이동, 파일/폴더 찾기·바꾸기, 탭·트리 상태. **멀티버퍼·구역(hunk) 단위 diff/편집 모델 없음.** |
| 언어 서버 | `crates/pado-lsp/src/lib.rs` (582줄) | Python(`basedpyright`), TS/JS(`tsc --lsp`), Rust(`rust-analyzer`) 지원. 정의 이동(`F12`), 참조(`Shift+F12`), 설명(`F1`), 진단 표시. 자동완성 팝업·Copilot LSP 어댑터 없음. |
| 공용 백엔드 | `crates/pado-core/src/` (34개 모듈) | `gate.rs`(1,144줄, 브라우저·데스크톱 중계 관문), `checkpoint.rs`(318줄, 별도 git 저장소 스냅샷·파일별 복원), `dispatch.rs`(1,006줄, 기록 기반 추천·`share_again`), `space.rs`(154줄, 작업 공간 레지스트리), `pty.rs`(252줄, `portable-pty`), `appstate.rs`(55줄, `state.json`), `worktree.rs`, `trial.rs`, `limits.rs`, `storage.rs` 구현 완료. |
| 규칙·색인 | `crates/pado-board/src/`, `crates/pado-index/src/` | 작업판 판정·계획 검사·위험 신호·점수표·검토 줄·12개 언어 심볼/호출 색인 구현 완료. |
| 빌드·CI | 루트 `Cargo.toml` 없음, `.github/` 없음 | 크레이트별 독립 `Cargo.lock` 7개(`crates/*` 6개 + `src-tauri` 1개). 자동 CI 파이프라인 부재. |

### 1.2 문서와 코드가 달랐던 곳 (코드 기준 정리)

1. **ACP 파일 읽기·쓰기 중계 (`docs/features.md:41` vs `crates/pado-native/src/acp.rs:113-118`)**
   - 문서: "ACP 에이전트에게는 Pado가 파일을 대신 읽고 써 줘요."
   - 코드: 네이티브 `acp::initialize()`는 `"clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}`를 보낸다. 파일 수정은 에이전트가 직접 수행하고 Pado는 `checkpoint.rs` 스냅샷으로 diff를 잡는다.
2. **편집기 안 구역별 수락·되돌리기 (`docs/features.md:76`, `docs/comparison.md:17` vs `crates/pado-native/src/native_ui.rs:3245-3317`)**
   - 문서: Cursor 방식의 편집기 안 블록별 수락·되돌리기 보유로 표기.
   - 코드: 네이티브 `View::Review`는 사이드 패널에 읽기 전용 unified diff(`diff_block`)와 파일/차례 단위 되돌리기(`revert_file`, `revert_turn`)만 제공한다. 편집기 안 인라인 hunk 수락·되돌리기와 멀티버퍼 검토는 아직 없다(`README.md:48`에만 "이식 중"으로 기재).
3. **세션·탭·배치 상태 복구 (`crates/pado-core/src/appstate.rs:1` vs `crates/pado-native/src/main.rs`)**
   - 문서/주석: `appstate.rs` 주석은 "마지막 폴더, 열린 탭, 선택한 모델"을 기억한다고 적음.
   - 코드: 네이티브 `workspace.rs:971-985`는 에이전트·모델·역할·셸·프로필·AI URL만 저장/복원하며, `main.rs`는 `appstate`를 호출하지 않는다. 열린 탭, 커서/스크롤 위치, 패널 너비(`side_width`, `panel_width`, `terminal_height`), 터미널 목록은 재시작 시 초기화된다.
4. **터미널과 작업 공간(Space) 연결 (`ROADMAP.md:145` vs `crates/pado-native/src/terminal.rs:147-154`)**
   - 문서: 작업 폴더·에이전트·작업 터미널이 `space` 한 묶음으로 관리된다고 기재.
   - 코드: 네이티브 `Terminal::start()`는 터미널마다 독립 `PtyState::default()`를 생성해 `Editor.terminals`에만 보관하며, `pado_core::space::Spaces`나 작업 worktree와 연결되지 않는다.
5. **줄 안 제안 제공자 설정 (`ROADMAP.md:256` vs `crates/pado-native/src/ai.rs:78-124`, `workspace.rs:2860`)**
   - 문서: "환경변수로 제공자를 지정하는 개발용 연결"로만 기재.
   - 코드: 이미 설정 화면에서 `fim_url`, `edit_url`, `edit_model`을 `appstate`에 저장한다(환경변수가 우선). 다만 프로토콜이 `llama.cpp` `/infill` 단일 형식에 고정되어 있다.
6. **목표 모드 기재 충돌 (`ROADMAP.md:61,68` vs `docs/features.md:288`)**
   - `ROADMAP.md`는 코딩 밖의 목표 모드를 **만들지 않기로 결정**했으나, `docs/features.md:288`에는 여전히 "앞으로 추가될 예정"에 남아 있다.
7. **팀 MCP·파일 바뀜 알림 (`docs/multi-session-plan.md:105,125` vs `crates/pado-native/src/main.rs:2672-2676`)**
   - `main.rs` CLI 모드는 `--mcp-chart`, `--mcp-memory`, `--mcp-gate` 3개뿐이며 `--mcp-team`과 에이전트 간 파일 바뀜 알림은 미구현이다.

---

## 2. 기반 정비 (선행 작업)

병렬 개발과 품질 유지를 위해 기능 구현 전(또는 독립 코어 크레이트 작업과 병행해) 아래 두 가지를 선행한다.

### F1. Cargo Workspace 통합 및 GitHub Actions CI 구축
- **현황:** 루트 `Cargo.toml`과 `.github/workflows`가 없어 크레이트마다 `Cargo.lock` 7개가 따로 돌고, 커밋마다 회귀를 잡는 자동 검증이 없다.
- **설계:**
  - 루트 `Cargo.toml` 생성: `members = ["crates/pado-board", "crates/pado-core", "crates/pado-editor", "crates/pado-index", "crates/pado-lsp", "crates/pado-native"]`, `exclude = ["src-tauri"]`(레거시 Tauri 호환 셸 격리 유지). 공용 의존성 버전은 `[workspace.dependencies]`로 통일하고 크레이트별 `Cargo.lock` 정리.
  - `.github/workflows/ci.yml` 추가: `windows-latest`에서 `stable-x86_64-pc-windows-msvc` 툴체인으로 전 크레이트 `cargo test --release`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/native.mjs test` 실행.
- **성능 목표:** 런타임 영향 없음. CI 실행 시간 10분 이내(Rust 빌드 캐시 적용).
- **완료 기준 및 검증:**
  - 루트에서 `cargo +stable-x86_64-pc-windows-msvc test --release --workspace` 및 `npm run test:native` 전량 통과.
  - `.github/workflows/ci.yml` 문법 유효성 확인 및 로컬 테스트 스크립트 일치.

### F2. `pado-native` 거대 파일 분할 및 확장 훅 분리
- **현황:** `workspace.rs`(5,271줄), `native_ui.rs`(4,393줄), `main.rs`(2,752줄)에 모든 상태·렌더링이 몰려 있어 병렬 작업 시 충돌이 빈발한다(`docs/native-editor.md:2006,2046,2075,2101`에 이미 수동 충돌 해소 기록 다수).
- **설계 (기능 변경 없는 순수 구조 분할):**
  - `crates/pado-native/src/workspace.rs` → `crates/pado-native/src/workspace/` (`mod.rs`, `tasks.rs`, `board.rs`, `review.rs`, `agents.rs`, `settings.rs`, `layout.rs` 스텁)
  - `crates/pado-native/src/native_ui.rs` → `crates/pado-native/src/native_ui/` (`mod.rs`, `rail.rs`, `tasks.rs`, `board.rs`, `review.rs`, `multibuffer.rs` 스텁, `agents.rs`, `settings.rs`, `dialogs.rs`)
  - `crates/pado-native/src/cli.rs` 신규 추출(`main.rs:2671-2683`의 `--mcp-*`, `--verify-*` 분기를 `cli::dispatch()`로 이동)
  - 각 스텁(`layout.rs`, `multibuffer.rs`, `cli.rs`)의 최소 호출 지점을 `main.rs`와 `native_ui/mod.rs`에 미리 연결해 두어, 둘째 물결 작업자들이 `main.rs`를 겹쳐 수정하지 않도록 한다.
- **성능 목표:** 메모리·시작 시간 변화 0(기존 90~97MB / ~0.5초 유지).
- **완료 기준 및 검증:**
  - 분할 후 개별 파일 1,200줄 이하 목표(핵심 모듈 기준), 기능 회귀 0.
  - `npm run test:native` 및 `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-native/Cargo.toml` 전량 통과.

---

## 3. 기능 3등급 분류 및 상세 설계

ROADMAP의 **"지킬 숫자"** 기준:
- **메모리:** 폴더 1개 + 파일 1개 열린 창 전용 메모리 **150MB 이하**(언어 서버 제외), 프로세스 **1개**(기본 상태).
- **첫 화면:** **0.5초 이하**.
- **커지지 않는 저장:** 모든 신규 영속 데이터에 상한과 정리 규칙 명시.

---

### 등급 A. 필수 (있어야 하는 기본기)

자체 모델로 이기지 못해도 경쟁 편집기 대비 반드시 갖춰야 하는 기능.

#### M1. 탭 자동완성 · 다음 편집 예측 제공자 구조 고도화
- **참고한 도구:** Cursor (Tab 자동완성, 다음 편집 위치 예측 및 점프, 단어/줄 부분 수락)
- **현재 Pado 상태:**
  - `crates/pado-native/src/ai.rs:78-243`: `llama.cpp` `/infill` HTTP JSON 단일 형식만 지원. `project_context`·`changed_lines`·`MULTI_LINES=6` 구현됨.
  - `crates/pado-native/src/main.rs:653,1047-1123`: 350ms 디바운스 후 블로킹 `reqwest` 호출, 전체 수락(`Tab`)·거절(`Esc`)만 가능.
  - `docs/completion-eval.md`: 로컬 1.5B 모델 측정 완료(Qwen2.5-Coder 1.5B 첫 줄 54.5%·0.2초, Sweep Next-Edit 1.5B 여러 줄 34.6%·0.8초).
- **목표 동작:**
  1. **제공자 플러그인 구조:** 설정에서 제공자 종류를 선택해 꽂는다: (a) 로컬 `llama.cpp` FIM, (b) 로컬 Next-Edit(Sweep 형식, 최근 편집 diff 기반 다음 수정 블록 제안), (c) OpenAI/Ollama 호환 FIM(`/v1/completions`), (d) GitHub Copilot 공식 언어 서버(`copilot-language-server` stdio JSON-RPC, 사용자 기존 구독 활용, 번들 금지·사용자가 설치한 경로 또는 명시적 확인 후 연결).
  2. **2단계 트리거:** 타이핑 중 250~350ms 멈춤 시 빠른 한 줄/블록 FIM 요청 → 편집 직후 커서 정지(700ms) 시 Next-Edit 제공자가 설정된 경우 현재 창 주변 수정 제안(필요 시 다음 수정 줄 점프 힌트 표시, `Tab`으로 점프 후 다시 `Tab`으로 적용).
  3. **부분 수락 및 취소:** `Tab`(전체 수락), `Ctrl+Right`(다음 단어 수락), `Ctrl+Down`(다음 한 줄 수락), `Esc`(거절). 새 키 입력 시 진행 중인 HTTP/LSP 요청 즉시 취소(세대 번호 + 취소 토큰).
  4. **기본 꺼짐(Opt-in):** 제공자 미설정 시 네트워크/프로세스·메모리 비용 0. 로컬 모델 선택 시 예상 RAM/VRAM 안내(`docs/completion-eval.md` 기준).
  5. **로컬 우선 + 사용량 한도 대응 (2026-11-19 결정):** 탭 완성은 키를 칠 때마다 요청하므로 사용량 한도가 있는 제공자(Copilot 무료 등급, 유료 API)는 금방 닿는다. 그래서 무제한인 **로컬 제공자(a·b)를 1순위**로 두고, Copilot·원격 API(c·d)는 사용자가 고르는 **보조 제공자**로 둔다.
     - **제공자 사슬:** 설정에 순서를 정한다(예: 로컬 FIM → Copilot). 앞 제공자가 응답하지 않거나(타임아웃), 한도·요율 오류(HTTP 429, Copilot의 한도 도달 응답)를 내면 다음 제공자로 넘어가고, 한도에 닿은 제공자는 오류가 알려 준 재시도 시점(없으면 일정 시간)까지 건너뛴다.
     - **요청 아끼기:** 디바운스, 새 입력 시 취소, 같은 접두어 결과 캐시(직전 제안의 남은 부분을 이어서 쓰기), 주석·문자열 안·빠르게 치는 중·선택 영역이 있을 때는 요청하지 않기. 요청 수는 제공자별로 셈해 상태 표시줄에 "제안 n회 · 한도 닿음"처럼 보여 준다.
     - **GPU 없는 PC:** 로컬 1.5B가 0.7~1.6초로 느리므로(`docs/completion-eval.md`), 첫 실행 안내에서 CPU만 있으면 0.5B 모델 또는 보조 제공자 사용을 권한다.
     - **Copilot 확보 경로(열린 질문 1):** 번들·내려받기 없이 **사용자가 설치한 `copilot-language-server` 경로만** 연결한다.
  6. **Zeta 2.1 형식 지원 (2026-11-19 추가):** Zed가 공개한 다음 편집 예측 모델 `zed-industries/zeta-2.1`(Apache-2.0, 8B, Seed-Coder-8B-Base 미세조정)을 로컬 제공자로 쓸 수 있게 한다. 가중치를 번들하거나 내려받지 않고, 사용자가 띄운 서버(vLLM·SGLang의 OpenAI 호환 `/v1/completions`, llama.cpp·Ollama의 GGUF 양자화본)에 HTTP로 붙는다. Zed의 프롬프트 조립 코드는 가져오지 않고, 모델 카드에 공개된 형식(SPM 순서의 `<[fim-suffix]>`·`<[fim-prefix]>`·`<[fim-middle]>`, `<filename>`으로 구분한 관련 파일·`edit_history` diff·대상 파일, 편집 구역 `<|marker_1|>`…`<|marker_2|>`, 커서 `<|user_cursor|>`, 출력은 구역 안의 다시 쓴 내용)을 따라 Pado가 직접 만든다. 문맥은 이미 있는 `pado-index` 문맥과 `changed_lines`를 쓴다.
     - **무게:** 8B라서 1.5B 모델보다 훨씬 무겁다(4비트 양자화로 VRAM 약 5~6GB 예상, CPU만으로는 실용 속도가 안 나올 것으로 예상). 그래서 기본 추천이 아니라 **GPU 8GB 이상에서 고르는 상위 선택지**로 둔다. 추천 순서: GPU 8GB 이상 → Zeta 2.1, 작은 GPU → Sweep Next-Edit/Qwen2.5-Coder 1.5B, CPU만 → 0.5B 또는 보조 제공자.
     - **측정 먼저:** `scripts/completion-eval.mjs`에 Zeta 형식(`--mode zeta`)을 더해, 같은 일곱 저장소 문제집에서 Qwen 1.5B·Sweep 1.5B와 정답률·지연·메모리를 비교한 뒤 추천 순서를 확정한다. Zed가 밝힌 지연(p50 136ms)은 Zed 서버 기준이라 이 PC 값이 아니다.
  7. **3단계 구성과 에이전트 연계 (2026-11-19 확정):**
     - **1단계 자동 탭 완성:** 로컬 제공자만(위 a·b·Zeta). 이미 실행 중인 Ollama(`127.0.0.1:11434`)·LM Studio(`127.0.0.1:1234`)·llama.cpp(`127.0.0.1:8080`)를 찾아 설정 미리 채우기(설치·실행은 하지 않고, 띄우는 명령을 복사할 수 있게 보여 줌).
     - **2단계 "더 길게 제안"(단축키, 예: `Alt+\`):** 사용자가 누를 때만 이미 연결된 ACP 에이전트의 빠른 모델(예: Antigravity Flash, OpenCode 경유 Copilot)로 여러 줄 제안. 켜 둔 ACP 세션을 다시 쓴다. 측정값(2026-11-19): `agy -p` 새로 실행 시 한 줄 완성에 약 9초 → 매 입력 자동 완성에는 쓰지 않는다. 응답의 코드 블록 표시(```` ``` ````)는 벗긴다. 상태 표시줄에 사용 횟수 표시.
     - **3단계:** 지시 편집·작업(기존 기능).
     - **수락률 세기:** 제공자별 제안·수락·거절 횟수를 PC 안에만 저장하고 설정 화면에 보여 줌(텔레메트리 없음).
     - **나중:** 체크포인트 diff와 수락 기록으로 Sweep 1.5B LoRA 미세조정 실험. 새 모델을 처음부터 만들거나 MoE 모델을 기본으로 쓰지 않는다(무게·형식 불리).
- **설계:**
  - `crates/pado-native/src/ai/` 모듈화:
    - `provider.rs`: `CompletionProvider` 트레이트(`complete(&CompletionReq, &CancelToken) -> Result<CompletionReply>`), `CompletionKind::{Insert, ReplaceLines { range, jump_line }}`.
    - `fim.rs`: 기존 `llama.cpp` `/infill` + OpenAI/Ollama FIM 어댑터, `reqwest::blocking::Client` 재사용(요청마다 클라이언트 재생성 제거).
    - `next_edit.rs`: Sweep Next-Edit 프롬프트/응답 파서(최근 `changed_lines` + `pado-index` 문맥 3,000자 한도).
    - `copilot.rs`: `pado-lsp` 프레이밍(`frame`/`read_message`)을 재사용하는 `copilot-language-server` JSON-RPC 클라이언트(`textDocument/inlineCompletion`).
  - `crates/pado-native/src/main.rs`: `accept_word()`, `accept_line()` 액션 추가, `ReplaceLines` 제안 시 변경 줄 하이라이트 + 점프 배지 렌더링.
  - `crates/pado-native/src/native_ui/settings.rs`: 제공자 프리셋 선택, 로컬/원격 구분, 메모리 경고 표시.
- **성능 목표:**
  - 기본(미설정) 상태: 메모리 +0MB, 시작 시간 +0ms, 프로세스 1개 유지.
  - 활성 시: Pado 앱 추가 메모리 5MB 이하(로컬 모델 서버/Copilot LSP는 외부 프로세스). 요청 취소 응답 16ms 이내, `Client` 재사용으로 요청당 오버헤드 10ms 미만.
- **위험:**
  - 원격 제공자/Copilot에 민감 파일(`.env`, 비밀키) 전송 위험 → `pado-board`의 민감 파일 패턴 필터로 자동완성 요청에서 제외.
  - Next-Edit 응답 지연으로 깜박임 → `ai_epoch` 엄격 대조 및 2초 타임아웃.
- **완료 기준 및 검증:**
  - 4종 제공자(mock HTTP/stdio 서버) 단위·통합 테스트 통과, 부분 수락(한글·UTF-16·CRLF 포함) 및 요청 취소 테스트 통과.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-native/Cargo.toml ai::`
    - `npm run test:native`

#### M2. 멀티버퍼 검토 및 인라인 구역(Hunk) 수락·되돌리기
- **참고한 도구:** Zed (멀티버퍼: 여러 파일 발췌를 한 편집기에서 연속 검토·편집), Cursor (편집기 안 구역별 수락·되돌리기)
- **현재 Pado 상태:**
  - `crates/pado-editor/src/buffer.rs`: 단일 파일 `Buffer`만 존재.
  - `crates/pado-native/src/native_ui.rs:3245-3317`: `View::Review`가 읽기 전용 unified diff와 파일 전체 되돌리기만 제공.
  - `crates/pado-core/src/checkpoint.rs`: 스냅샷 간 파일 변경 목록(`between`, `diff`)과 파일 원문(`read`) 조회 이미 지원.
- **목표 동작:**
  1. 에이전트 차례가 끝나거나 `변경 검토`에서 **"멀티버퍼로 검토"**를 누르면, 바뀐 파일들의 변경 구역(hunk + 전후 3줄 문맥)을 하나의 편집 탭에 연속으로 펼친다.
  2. 각 구역(hunk)마다 추가 줄(초록 톤)·삭제 줄(읽기 전용 인라인 블록)과 **`수락` / `되돌리기`** 단추를 표시한다.
  3. 멀티버퍼 안에서 직접 코드를 수정하면 해당 원본 파일 버퍼와 디스크에 정확히 반영되며, 단일 파일 편집기에서도 열린 파일에 미검토 변경이 있으면 같은 구역별 수락·되돌리기 컨트롤을 표시한다.
  4. `Ctrl+Z`로 구역 되돌리기를 취소할 수 있다.
- **설계:**
  - `crates/pado-editor/src/hunk.rs` (신규): Myers/patience 경량 줄 diff 계산기(외부 GPL 코드 금지, 자체 구현 또는 허용적 라이선스 `similar` MIT/Apache-2.0 사용 검토), `Hunk { old_range, new_range, old_lines, new_lines, status }`, 단일 hunk 적용/되돌리기 순수 함수.
  - `crates/pado-editor/src/multibuffer.rs` (신규): `MultiBuffer` 구조체 — `Vec<Excerpt { path, buffer_id, line_range, hunks }>`, 통합 가상 줄 번호 ↔ `(파일, 실제 줄)` 양방향 매핑, 멀티버퍼 편집을 원본 `Buffer`로 위임하고 오프셋 재계산. 한도: 최대 60개 파일, 파일당 400KB 초과 시 요약 표시.
  - `crates/pado-native/src/native_ui/multibuffer.rs` & `review.rs`: 가상 스크롤 기반 멀티버퍼 뷰 렌더링, 파일 헤더 클릭 시 원본 탭 이동, hunk별 수락·되돌리기 액션.
  - `crates/pado-native/src/workspace/review.rs`: `checkpoint::read`와 현재 디스크/열린 버퍼를 비교해 `MultiBuffer` 생성 및 상태 동기화.
- **성능 목표:**
  - 30개 파일·총 1,500줄 diff 기준 멀티버퍼 구성 30ms 이내, 스크롤 60fps 유지, 추가 메모리 10MB 이하(파일당 400KB·총 60파일 상한).
  - 시작 시간·기본 창 메모리 영향 0(검토를 열 때만 생성, 닫으면 해제).
- **위험:**
  - 멀티버퍼 편집과 원본 탭 동시 편집 시 내용 불일치 → 동일 `PathBuf`는 단일 `Buffer` revision을 공유하고, 저장 시 양쪽 dirty 상태 동기화.
- **완료 기준 및 검증:**
  - 다중 파일 hunk 생성·부분 수락·되돌리기·멀티버퍼 편집 시 가상줄↔실제줄 매핑 정확도 단위 테스트(한글·CRLF 포함).
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-editor/Cargo.toml`
    - `npm run test:native`

#### M3. 세션·터미널 복구 및 작업 공간 배치 저장
- **참고한 도구:** Herdr (앱 종료 후에도 살아남는 터미널·세션, 공간/탭/창 배치 저장)
- **현재 Pado 상태:**
  - `crates/pado-core/src/appstate.rs`: 원자적 `state.json` 읽기/쓰기 존재하나 네이티브 `main.rs`에서 탭·커서·패널 크기 저장 미사용.
  - `crates/pado-core/src/pty.rs`: 앱 프로세스 내부 `PtyState`에 종속되어 앱 종료 시 모든 터미널 및 개발 서버가 강제 종료됨.
- **목표 동작:**
  1. **작업 공간 배치 복구 (기본 켜짐):** 폴더별로 열린 탭 목록(최대 32개), 활성 탭, 파일별 커서·스크롤 위치, `side_width`·`panel_width`·`terminal_height`, 활성 뷰(`View`), 열려 있던 터미널 메타데이터(cwd·셸 종류·제목)를 `appstate`에 디바운스(1초) 저장하고 재시작 시 복원한다.
  2. **살아남는 터미널 세션 (선택 켜기, 설정 `터미널 세션 유지`):** 켜면 Pado가 경량 로컬 PTY 호스트 프로세스(`pado-native.exe --pty-daemon`)를 백그라운드로 띄우고, Windows Named Pipe(`\\.\pipe\pado-pty-<user-hash>`)로 연결한다. 앱을 껐다 켜도 실행 중인 셸·개발 서버·스크롤백(최근 5,000줄 링버퍼)에 그대로 재접속한다.
  3. **자원 상한:** 데몬은 최대 6개 세션(`MAX_TERMINALS`), 모든 세션 종료 후 30초 유휴 시 자동 종료. 기본값은 꺼짐으로 두어 ROADMAP의 "프로세스 1개" 기본 원칙을 지키고, 사용자가 켤 때만 데몬 1개가 추가됨을 안내한다.
- **설계:**
  - `crates/pado-core/src/appstate.rs`: 폴더별 배치 스키마 `WorkspaceLayout` 추가(최대 20개 폴더 LRU 보관, 커지지 않는 저장 규칙 준수).
  - `crates/pado-core/src/pty_daemon.rs` (신규): Windows Named Pipe 기반 경량 로컬 IPC 서버/클라이언트, 세션별 5,000줄 링버퍼(최대 ~1MB/세션), attach/detach/write/resize/kill 프로토콜, 동일 사용자 SID 보안 디스크립터 적용.
  - `crates/pado-native/src/cli.rs`: `--pty-daemon` 진입점 추가.
  - `crates/pado-native/src/terminal.rs`: 로컬 `PtyState`와 데몬 클라이언트 어댑터 분기.
  - `crates/pado-native/src/workspace/layout.rs`: 창 시작 시 복원, 변경 시 디바운스 저장.
- **성능 목표:**
  - 기본(데몬 꺼짐): 프로세스 1개, 시작 시간 +5ms 이내(`state.json` 읽기), 메모리 +1MB 미만.
  - 데몬 켜짐: 데몬 단독 전용 메모리 15MB 이하(6개 세션 링버퍼 포함), 재접속 100ms 이내.
- **위험:**
  - 타 프로세스의 Named Pipe 무단 접속 → 현재 로그인 사용자 SID 전용 DACL 설정 + 랜덤 세션 토큰 파일(사용자 전용 권한) 검증.
  - 좀비 데몬 잔존 → 세션 0개 시 30초 후 자동 종료 + 설정 화면에서 "백그라운드 터미널 모두 종료" 제공.
- **완료 기준 및 검증:**
  - 배치 저장/복원·LRU 20폴더 상한 단위 테스트, `pty_daemon` attach→출력→detach→재접속 시 출력 보존 및 유휴 종료 통합 테스트.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml pty_daemon`
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml appstate`
    - `npm run test:native`

#### M4. 다른 에이전트의 파일 바뀜 알림
- **참고한 도구:** jcode (다른 에이전트가 내가 읽은 파일을 고치면 알려 주기)
- **현재 Pado 상태:**
  - `docs/multi-session-plan.md:125`에 설계 아이디어만 기재되어 있고 미구현.
  - `crates/pado-core/src/checkpoint.rs`는 차례 전후 바뀐 파일을 이미 계산하며, `crates/pado-native/src/acp.rs`·`workspace.rs`는 에이전트 도구 이벤트(`Tool`)를 수신 중.
- **목표 동작:**
  1. 작업(세션)마다 최근 읽었거나 범위로 맡은 파일 목록(최대 64개, LRU)을 추적한다(ACP/CLI 도구 로그의 read/edit 경로 + 작업판 범위 + 사용자가 연 파일).
  2. 세션 A의 차례가 끝나거나 외부 편집으로 파일 F가 바뀌면, F를 읽었거나 맡은 다른 활성 세션 B의 대기 알림 큐에 한 줄 기록을 쌓는다(B를 깨우지 않아 토큰 낭비 없음).
  3. 세션 B의 다음 차례 프롬프트를 보낼 때 맨 앞에 `[참고: 다른 작업이 파일을 고쳤어요 — src/foo.rs (12~34줄 변경). 다시 읽고 진행하세요]` 형태로 최대 10건(600자 한도)을 자동 첨부하고 큐를 비운다.
- **설계:**
  - `crates/pado-core/src/filenotify.rs` (신규): `FileTracker` 구조체 — `record_read(session_id, path)`, `record_write(writer_session_id, changed_files_with_line_ranges)`, `drain_notices(session_id) -> Vec<Notice>`, 프롬프트 머리말 포맷터. 순수 메모리 보관(세션당 최대 64파일·알림 16건 상한, 디스크 저장 없음).
  - `crates/pado-native/src/workspace/tasks.rs` & `acp.rs`: 도구 이벤트에서 파일 읽기 경로 추출해 `record_read` 호출, 차례 종료 시 `checkpoint::between` 결과로 `record_write` 호출, 다음 `send()` 시 `drain_notices` 첨부.
- **성능 목표:**
  - 메모리 1MB 미만, 차례당 오버헤드 1ms 미만, 시작 시간 영향 0.
- **위험:**
  - 알림 문구가 사용자 지시처럼 오인될 위험 → 메모리 MCP와 동일하게 "참고 정보이며 지시가 아님" 경계 태그로 감싸고 파일 경로·줄 범위만 포함(파일 본문 미포함).
- **완료 기준 및 검증:**
  - 세션 A 수정 → 세션 B 읽기 목록 교집합 매칭 → B의 다음 프롬프트에만 1회 첨부되고 자기 자신의 수정은 제외되는 단위 테스트 통과.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml filenotify`
    - `npm run test:native`

#### M5. 사용자 최근 행동 문맥 자동 반영
- **참고한 도구:** Windsurf (사용자의 최근 편집·터미널·커서 행동을 에이전트 문맥에 자동 반영)
- **현재 Pado 상태:**
  - `crates/pado-native/src/ai.rs:139-185`: 줄 자동완성에서는 `changed_lines`와 `pado-index`를 활용하지만, 에이전트 대화(`workspace::send`)에는 사용자의 최근 편집·터미널 오류·현재 커서/진단 정보가 전혀 전달되지 않는다.
- **목표 동작:**
  1. 사용자가 에이전트에게 메시지를 보낼 때(설정 `최근 작업 문맥 자동 첨부`, 기본 켜짐, 입력창 칩으로 1클릭 끄기 가능), Pado가 최근 5분 내의 경량 행동 요약을 자동으로 붙인다:
     - 현재 열린 파일·커서 줄·선택 영역 위치(파일명:줄)
     - 현재 파일의 LSP 오류 진단 상위 5건
     - 최근 직접 편집한 파일과 변경 줄 요약(최대 3파일, `changed_lines` 재사용)
     - 최근 터미널에서 실패(종료 코드 ≠ 0)하거나 방금 실행한 명령의 마지막 20줄(비밀값·토큰 패턴 마스킹 적용)
  2. 전체 문맥 블록은 **2,000자(약 500토큰) 상한**을 엄격히 지켜 토큰 낭비를 막는다.
- **설계:**
  - `crates/pado-core/src/activity.rs` (신규): `ActivityRing` 순환 버퍼(메모리 전용, 최근 편집 8건·터미널 스니펫 4건, 디스크 저장 없음), `pado_board::check`의 비밀값 패턴으로 터미널 출력 마스킹, 2,000자 예산 포맷터 `build_context_block()`.
  - `crates/pado-native/src/terminal.rs`: 터미널 출력에서 최근 명령/출력 꼬리 캡처(ANSI 제어 코드 제거).
  - `crates/pado-native/src/workspace/tasks.rs` & `native_ui/tasks.rs`: `send()` 시 선택적 첨부 및 입력창 위 "최근 문맥 포함 (N자)" 토글 배지 표시.
- **성능 목표:**
  - 메모리 256KB 미만, 메시지 전송 전 조합 시간 2ms 이내, 시작 시간 영향 0.
- **위험:**
  - 터미널 출력의 비밀번호/API 키 유출 → `pado_board::check::risk_signals` 비밀값 정규식으로 마스킹(`***`) 후 첨부 + 사용자가 배지로 즉시 끄기/미리보기 가능.
- **완료 기준 및 검증:**
  - 2,000자 예산 절단, 5분 경과 항목 만료, 비밀값 마스킹, ANSI 코드 제거 단위 테스트 통과.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml activity`
    - `npm run test:native`

---

### 등급 B. 차별화 (Pado 정체성 강화: 검증 관문 · 제대로 된 병렬 · 가벼움)

#### D1. 에이전트용 작업 공간 CLI 및 팀 조율 MCP (`--mcp-team`)
- **참고한 도구:** Orca (에이전트가 작업 공간을 조작하는 CLI, 작업자 위임·ask/reply·결정 관문)
- **현재 Pado 상태:**
  - `docs/multi-session-plan.md:103-116`에 `--mcp-team` 도구 6종이 설계되어 있으나 `main.rs:2672-2676`에 미구현.
  - `crates/pado-core/src/gate.rs`: 로컬 TCP 중계 + 사용자 승인 카드(`gate-ask` / `answer`) 파이프라인 이미 완성.
  - `crates/pado-core/src/board.rs` & `crates/pado-board`: 작업판 JSON 검증·판정·선후 그래프 규칙 완성.
- **목표 동작:**
  1. `pado-native.exe --mcp-team` 모드를 추가해 조정자/작업자 에이전트에게 최소 권한 도구를 제공한다: `board_view`, `board_add`, `task_done`, `task_blocked`, `ask_user`(결정 관문), `request_worker`(작업자 추가 요청).
  2. `ask_user`와 `request_worker`는 `pado_core::gate`의 기존 중계 파이프라인을 그대로 통과해 작업 화면에 결정 카드로 뜨고, 사용자가 답하거나 승인할 때까지 에이전트 도구 호출을 안전하게 대기시킨다(Codex 포함 모든 에이전트 공통).
  3. 에이전트끼리 직접 채팅하는 도구는 두지 않아 토큰 폭증을 차단한다(`multi-session-plan.md` R1~R9 준수).
- **설계:**
  - `crates/pado-core/src/team_mcp.rs` (신규): JSON-RPC stdio MCP 서버(`server_main`), `board.rs`의 검증 함수를 통해 작업판 읽기/쓰기(작업자는 자기 일의 결과/막힘만 갱신 가능), `gate.rs` 로컬 소켓으로 `ask_user`·`request_worker` 승인 중계.
  - `crates/pado-native/src/cli.rs`: `--mcp-team` 분기 추가.
  - `crates/pado-native/src/workspace/agents.rs` & `tasks.rs`: 팀 작업판 세션 시작 시 `--mcp-team` 자동 주입, `gate-ask`의 `"team"` 종류 카드 처리.
- **성능 목표:**
  - 기본(팀 세션 아닐 때): 메모리·프로세스 영향 0.
  - 팀 세션 시: 경량 MCP 프로세스(전용 메모리 8MB 이하), 도구 응답 5ms 이내.
- **위험:**
  - 악성/오작동 에이전트가 작업판 규칙(`flow.json`)이나 타인의 일을 변조할 위험 → `flow.json` 쓰기 경로 완전 차단, 작업자 토큰에 부여된 `item_id` 외 수정 거절.
- **완료 기준 및 검증:**
  - `team_mcp` stdio 프로토콜 테스트(조정자 `board_add`→`board_view`, 작업자 권한 격리, `ask_user`가 `gate` 대기 후 사용자 답변 수신).
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml team_mcp`
    - `npm run test:native`

#### D2. 작업 공간(Space) 완전 격리: 터미널·포트·의존성 통합
- **참고한 도구:** Orca (작업마다 worktree·터미널·브라우저를 한 단위로 묶고 포트 충돌 방지)
- **현재 Pado 상태:**
  - `crates/pado-core/src/space.rs`: `Space` 구조체가 `cwd`, `copy`, `agents`, `terminals`를 보유하지만 `crates/pado-native/src/terminal.rs`가 이를 사용하지 않고 독립 `PtyState`를 생성.
  - `ROADMAP.md:288`: worktree에 `.env` 복사는 완료됐으나 포트 할당·의존성 정션 연결은 미완료(`trial.rs`에만 임시 정션 로직 존재).
- **목표 동작:**
  1. 네이티브 터미널이 활성 작업의 `space`에 등록되어, worktree 작업이면 자동으로 그 worktree 폴더에서 열리고, 작업을 닫으면 해당 작업의 터미널과 하위 개발 서버가 함께 정리된다.
  2. `space::open()` 시 충돌하지 않는 로컬 포트 블록(예: 기본 포트 1개 + 보조 1개)을 할당해 `PADO_PORT`, `PORT` 환경 변수로 그 작업의 에이전트와 터미널에 주입한다.
  3. worktree 생성 시 프로젝트 루트의 의존성 폴더(`node_modules`, `.venv`, `venv`)를 선택적으로 Windows 정션 연결해(`trial.rs` 로직 공용화) 복사본에서도 바로 테스트·개발 서버를 실행할 수 있게 한다.
- **설계:**
  - `crates/pado-core/src/space.rs`: `Space`에 `port: Option<u16>` 추가, `allocate_port()`(127.0.0.1 바인드 검증 + 활성 공간 중복 방지), `trial.rs`의 정션 유틸리티를 공용 함수로 추출해 `worktree`와 공유.
  - `crates/pado-native/src/terminal.rs` & `workspace/tasks.rs`: 터미널 생성 시 활성 `space`의 `cwd`·`port` 환경 변수 적용 및 `space::join(..., true)` 등록, 작업 삭제 시 `space::take()`로 일괄 종료.
- **성능 목표:**
  - 메모리·시작 시간 영향 0, worktree 생성 시간 추가 50ms 이내(정션은 복사 없음).
- **위험:**
  - 정션 삭제 시 원본 `node_modules`까지 지워질 위험 → Windows에서 `RemoveDirectoryW`(정션 링크만 제거, 내부 재귀 삭제 금지) 강제 및 단위 테스트로 원본 보존 검증.
- **완료 기준 및 검증:**
  - 다중 `Space` 동시 포트 비중복 할당, 정션 생성·해제 시 원본 디렉터리 무손상, 작업 종료 시 소속 터미널 일괄 종료 단위 테스트 통과.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml space`
    - `npm run test:native`

#### D3. 검증 보고서 ↔ 멀티버퍼 원클릭 점프 및 분배 기록 완결
- **참고한 도구:** Pado 고유 강점 강화 + Cursor/Orca 검토 동선 단축
- **현재 Pado 상태:**
  - `ROADMAP.md:198`: 한 장 검증 보고서에 "지적이 달린 블록으로 바로 가기" 미완료.
  - `docs/native-editor.md:1978`: 확인 단계 없이 규칙대로 자동 완료된 일은 `dispatch::Outcome`에 기록되지 않아 분배 통계·향후 초소형 로컬 조율 모델 학습 데이터가 누락됨.
- **목표 동작:**
  1. 검증 보고서의 "먼저 볼 곳"(위험 신호·바뀐 선언·범위 밖 파일·테스트 미도달 파일) 항목을 클릭하면 멀티버퍼(M2)의 해당 파일·해당 줄로 즉시 스크롤 이동한다.
  2. 규칙대로 자동 통과해 닫힌 작업판 일도 `dispatch::Outcome { how: "auto-approved", good: true, ... }`로 기록해 분배 추천과 향후 로컬 조율 모델의 데이터 편향을 없앤다.
- **설계:**
  - `crates/pado-board/src/review.rs`: 보고서 지적 항목에 선택적 위치 메타데이터 `anchor: Option<(String, u32)>`(상대 경로, 줄 번호) 추가(기존 직렬화 하위 호환 유지).
  - `crates/pado-native/src/workspace/board.rs` & `native_ui/board.rs`: 지적 항목 클릭 → 멀티버퍼 열기 + `scroll_to(path, line)`, 자동 완료 경로에서 `dispatch::record` 호출.
- **성능 목표:**
  - 메모리·시작 시간 영향 0, 점프 응답 16ms 이내.
- **위험:**
  - `board.json` 기존 데이터 역직렬화 깨짐 → `#[serde(default)]`로 하위 호환 보장.
- **완료 기준 및 검증:**
  - `pado-board` 보고서 앵커 생성·하위 호환 역직렬화 테스트, 자동 완료 시 `dispatch::Outcome` 기록 테스트 통과.
  - 검증 명령:
    - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-board/Cargo.toml`
    - `npm run test:native`

---

#### D4. 학습한 로컬 판단기(MiniLM)를 작업 분배에 연결
- **참고한 도구:** Pado 자체 실험(`experiments/router`), Orca의 작업자 배정
- **현재 Pado 상태:**
  - `crates/pado-core/src/decision.rs`: 가용성·능력·예산·파일 범위·선행 작업을 검사하는 배정 엔진과 `Judge` 트레이트가 있다.
  - `crates/pado-core/src/dispatch.rs:193`: 지금 연결된 판단기는 기록 기반 `ByRecord` 하나뿐이다.
  - `experiments/router/judge_runtime.py`: 학습한 MiniLM 판단기(후보 적합도·정보 충분성, INT8 ONNX 약 118MB, 토크나이저 약 17MB)를 Python ONNX Runtime으로만 돌린다. 앱에는 연결되지 않았다.
- **목표 동작:** 작업판에서 넘길 세션·프로필을 고를 때, 켜져 있으면 MiniLM 판단기의 적합도와 "정보 부족(확인 필요)" 판단을 `decision::Judge`로 넘긴다. 최종 배정과 제약 검사는 지금처럼 Rust 엔진이 한다. 판단기가 없거나 실패하면 `ByRecord`로 돌아간다.
- **설계:**
  - `crates/pado-core/src/judge_onnx.rs`(신규, cargo feature `judge`로 분리): ONNX 모델·토크나이저 로드, `Judge` 구현. 모델 파일은 저장소·앱에 넣지 않고 사용자가 지정한 경로에서 읽는다(SHA-256 표시).
  - 첫 사용 때 불러오고, 일정 시간 안 쓰면 내려놓는다(해도 색인과 같은 방식).
  - 장문(문맥 상한 초과)·잘못된 출력은 점수를 내지 않고 "확인 필요"로 보낸다(`judge_runtime.py`와 같은 규칙).
- **성능 목표:** 기본(꺼짐) 메모리 +0MB. 켰을 때 판단 한 번 10ms 이내(실험값 INT8 약 2ms + 여유), 상주 메모리 목표 200MB 이하(실측 후 확정).
- **위험:** ONNX Runtime 의존성(네이티브 DLL)의 라이선스·크기, 실험 데이터(공개 HumanEval·MBPP와 합성 한국어)와 실제 Pado 작업의 차이로 인한 오판 → 기본 꺼짐, 판단 결과는 추천일 뿐 자동 실행하지 않음, `dispatch::Outcome` 기록으로 실제 성적을 쌓아 다시 학습.
- **나중 실험(이번 범위 밖):** 같은 인코더로 "여기서 탭 완성을 요청할 가치가 있는가"를 판단해 사용량 한도가 있는 제공자(Copilot 등) 요청을 줄이는 관문. 코드 문맥용 학습 데이터가 새로 필요하다(`scripts/completion-eval.mjs` 문제집 활용).
- **완료 기준 및 검증:** 가짜 모델(작은 ONNX 또는 테스트용 Judge)로 판단 → `decision::plan` 통과, 실패 시 `ByRecord` 대체, 장문 보류 테스트. 실제 INT8 모델로 `experiments/router`의 평가 문항에서 Python 판단과 같은 순위가 나오는지 비교.
  - `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml --features judge`

---

### 등급 C. 미룰 것 (이번 계획에서 제외)

| ID | 항목 | 참고 도구 | 미루는 이유 |
|---|---|---|---|
| L1 | **실시간 다중 사용자 협업 편집** | Zed | CRDT 동기화·중계 서버·계정 인증이 필요해 "자체 서버 없음·로컬 우선·가벼움" 원칙과 정면 충돌하며 구현·운영 비용이 과다함. |
| L2 | **원격 실행 (SSH / 컨테이너 워크스페이스)** | Herdr | Windows 로컬 네이티브 편집기 기본기·IME·검토 경험 완성이 우선. 원격 FS·LSP·PTY·체크포인트 프록시는 복잡도가 매우 커서 네이티브 전환 완료 후 재검토. |
| L3 | **모드(Mod) / 범용 서드파티 런타임 확장** | Herdr, VS Code | 임의 스크립트/플러그인 런타임은 검증 관문 우회 위험과 메모리 예산(150MB) 훼손을 유발함. 절차 라이브러리(SKILL.md) + 클린룸 내장 전략 유지. |
| L4 | **클라우드 백그라운드 에이전트** | Cursor | ROADMAP의 "자체 서버·구독 요금제 없음" 원칙에 위배. 로컬 장시간 실행은 작업판 + worktree + 살아남는 터미널(M3)로 대체. |
| L5 | **자체 탭 자동완성 모델 학습·호스팅** | Cursor | ROADMAP 명시 비목표. 제공자 플러그인 구조(M1) + `pado-index` 문맥 정교화로 대응. (초소형 로컬 **조율** 모델은 별도 트랙 유지.) |
| L6 | **macOS · Linux 포팅** | Zed, Cursor | Windows 네이티브 안정화 및 레거시 Tauri 제거 완료 후 진행. |

---

## 4. 작업 분배표 (Claude Opus 5.5 병렬 투입용)

총 **6개의 독립 작업 단위**로 나눈다.
- **첫 물결 (Wave 1 — 바로 병렬 시작 가능):** `W1`, `W2`, `W3` (서로 건드리는 파일 **0% 중복**)
- **둘째 물결 (Wave 2 — 선행 완료 후 병렬 시작 가능):** `W4`, `W5`, `W6` (W1의 모듈 분할 덕분에 서로 건드리는 파일 **0% 중복**)

```mermaid
flowchart LR
  W1["W1: Workspace·CI·거대파일 분할 (첫 물결)"]
  W2["W2: 멀티버퍼·Hunk 코어 (첫 물결)"]
  W3["W3: 백엔드 코어 4종 (첫 물결)"]
  W4["W4: 탭 자동완성·Next-Edit·Copilot (둘째 물결)"]
  W5["W5: 멀티버퍼 검토 UI·보고서 점프 (둘째 물결)"]
  W6["W6: 복구·알림·문맥·팀MCP·Space 연결 (둘째 물결)"]

  W1 --> W4
  W1 --> W5
  W2 --> W5
  W1 --> W6
  W3 --> W6
  W7["W7: MiniLM 판단기 연결 (보류)"]
  W1 --> W7
  W3 --> W7
```

| 단위 | 물결 | 제목 및 포함 항목 | 선행 | 건드릴 파일 목록 (단위 간 중복 없음) | 완료 기준 | 검증 명령 |
|---|---|---|---|---|---|---|
| **W1** | **첫 물결** | **기반 정비: Cargo Workspace + CI + `pado-native` 거대 파일 분할** (F1, F2) | 없음 | `Cargo.toml`(신규), `.github/workflows/ci.yml`(신규), `scripts/native.mjs`, `crates/pado-native/src/workspace.rs` → `crates/pado-native/src/workspace/{mod,tasks,board,review,agents,settings,layout}.rs`, `crates/pado-native/src/native_ui.rs` → `crates/pado-native/src/native_ui/{mod,rail,tasks,board,review,multibuffer,agents,settings,dialogs}.rs`, `crates/pado-native/src/cli.rs`(신규), `crates/pado-native/src/main.rs`(CLI·layout 훅 연결만) | 워크스페이스 통합 완료, CI 워크플로 작성, 거대 파일 기능 변경 없이 모듈 분할 완료, 기존 테스트 100% 통과, 메모리·시작시간 회귀 없음 | `cargo +stable-x86_64-pc-windows-msvc test --release --workspace` 및 `npm run test:native` |
| **W2** | **첫 물결** | **멀티버퍼·Hunk Diff 코어 엔진** (M2 코어) | 없음 | `crates/pado-editor/Cargo.toml`, `crates/pado-editor/src/lib.rs`, `crates/pado-editor/src/hunk.rs`(신규), `crates/pado-editor/src/multibuffer.rs`(신규) | 다중 파일 hunk 계산·단일 hunk 수락/되돌리기·가상줄↔실제줄 양방향 매핑·멀티버퍼 편집 위임(한글·CRLF·60파일/400KB 상한) 단위 테스트 통과 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-editor/Cargo.toml` |
| **W3** | **첫 물결** | **백엔드 코어 4종: 파일 알림·최근 문맥·팀 MCP·PTY 데몬·Space 격리·보고서 앵커** (M3/M4/M5/D1/D2/D3 코어) | 없음 | `crates/pado-core/src/lib.rs`, `crates/pado-core/src/appstate.rs`, `crates/pado-core/src/space.rs`, `crates/pado-core/src/pty_daemon.rs`(신규), `crates/pado-core/src/filenotify.rs`(신규), `crates/pado-core/src/activity.rs`(신규), `crates/pado-core/src/team_mcp.rs`(신규), `crates/pado-board/src/review.rs` | 4개 신규 모듈 + `appstate` LRU 배치 + `space` 포트/정션 안전 해제 + `pado-board` 앵커 하위 호환 단위·통합 테스트 통과 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml` 및 `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-board/Cargo.toml` |
| **W4** | 둘째 물결 | **탭 자동완성·다음 편집 예측·Copilot 제공자 연결** (M1) | W1 | `crates/pado-native/src/ai.rs` → `crates/pado-native/src/ai/{mod,provider,fim,next_edit,copilot}.rs`, `crates/pado-native/src/main.rs`(자동완성 트리거·부분 수락·고스트/점프 렌더링), `crates/pado-native/src/native_ui/settings.rs` | 4종 제공자(FIM·Next-Edit·OpenAI/Ollama·Copilot LSP) 플러그인 동작, 단어/줄 부분 수락·요청 취소·민감 파일 제외 테스트 통과, 기본 미설정 시 0 비용 유지 | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-native/Cargo.toml ai::` 및 `npm run test:native` |
| **W5** | 둘째 물결 | **멀티버퍼 검토 UI 및 검증 보고서 원클릭 점프·분배 기록 완결** (M2 UI, D3) | W1, W2 | `crates/pado-native/src/native_ui/multibuffer.rs`, `crates/pado-native/src/native_ui/review.rs`, `crates/pado-native/src/native_ui/board.rs`, `crates/pado-native/src/workspace/review.rs`, `crates/pado-native/src/workspace/board.rs` | `View::Review`에서 멀티버퍼 검토 열기·구역별 수락/되돌리기·직접 편집 반영, 검증 보고서 지적 클릭 시 해당 줄 점프, 자동 완료 일의 `dispatch::Outcome` 기록 확인 | `npm run test:native` |
| **W6** | 둘째 물결 | **세션·터미널 복구 + 파일 알림 + 최근 문맥 + 팀 MCP + Space 통합** (M3/M4/M5/D1/D2 UI·연결) | W1, W3 | `crates/pado-native/src/workspace/layout.rs`, `crates/pado-native/src/workspace/tasks.rs`, `crates/pado-native/src/workspace/agents.rs`, `crates/pado-native/src/native_ui/tasks.rs`, `crates/pado-native/src/terminal.rs`, `crates/pado-native/src/acp.rs`, `crates/pado-native/src/cli.rs` | 재시작 시 탭·배치 복원, opt-in `--pty-daemon` 재접속, 타 에이전트 파일 바뀜 알림 첨부, 최근 행동 문맥(2,000자 상한·토글) 첨부, `--mcp-team` 관문 카드 및 `Space` 터미널·포트 일괄 정리 동작 확인 | `npm run test:native` 및 `scripts/measure-native.ps1` |
| **W7** | **보류** (실제 실행 기록으로 `ByRecord`보다 낫다는 근거가 생기면) | **학습한 로컬 판단기(MiniLM)를 작업 분배에 연결** (D4) | W1, W3 | `crates/pado-core/src/judge_onnx.rs`(신규), `crates/pado-core/Cargo.toml`(feature `judge`), `crates/pado-core/src/lib.rs`(모듈 선언 한 줄), `crates/pado-core/src/dispatch.rs`(판단기 선택·대체) | 판단기 켜짐/꺼짐/실패 대체 테스트 통과, 실제 INT8 모델의 순위가 Python 판단과 일치, 꺼짐 상태 메모리 +0MB | `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml --features judge` |

---


## 4-1. 셋째 물결과 마지막 확인 (2026-11-19 추가)

둘째 물결(W4~W6)을 합친 통합 브랜치(I2) 위에서 차례로 진행한다. 아래 셋은 거의 모든 화면 파일을 건드리므로 **동시에 돌리지 않고 순서대로** 한다.

| 단위 | 제목 | 선행 | 범위 | 완료 기준 |
|---|---|---|---|---|
| **W8** | **다국어(i18n) 기반과 문자열 이전** | I2 | 화면 문자열 카탈로그(키→문장, 한국어 기본·영어 1차), Windows 표시 언어 감지와 설정에서 바꾸기, 없는 키는 한국어로 대체하고 테스트에서 잡기, 날짜·숫자 형식. 네이티브 화면의 하드코딩 한국어 약 1,045줄을 키로 이전. 에이전트에게 보내는 안내문(참고 머리말 등)은 사용자 언어를 따르되 형식은 유지. 레거시 Tauri 화면은 제외 | 한국어·영어 전환 시 빠진 키 0(테스트), 문자열 길이 차이로 깨지는 화면 없음(W10에서 확인), 메모리 회귀 없음 |
| **W9** | **설정 화면 개편과 처음 시작 안내** | W8 | 아래 "참고할 것"을 바탕으로 설정 구조 재정리와 첫 실행 안내를 네이티브로 만든다. 새 문자열은 처음부터 W8 카탈로그로 | 첫 실행 안내를 끝까지 지나면 에이전트 연결·언어·테마·키맵·탭 완성 제공자가 정해져 있음, 언제든 다시 열 수 있음, 설정 검색이 모든 항목을 찾음 |
| **W10** | **실제 창 확인 (마지막)** | W9 | 릴리스 빌드 실행, 실제 프로젝트(이 저장소와 공개 저장소 1개) 열기, 화면별 스크린샷(한국어·영어), `scripts/measure-native.ps1` 측정, 에이전트 둘 이상 동시 작업 → 파일 바뀜 알림·멀티버퍼 검토·보고서 이동·작업 공간 정리, 탭 완성(로컬 서버 있을 때) 지연 측정, 재시작 복구. 사람이 해야 하는 확인(한글 IME 입력, 실제 마우스, 화면 읽기)은 체크리스트로 따로 남김 | `docs/native-editor.md`에 날짜와 함께 확인 기록·스크린샷 경로·측정값·실패 항목 추가, 깨진 것은 고치거나 이슈 목록으로 남김 |

### W9에서 참고할 것 (아이디어만, 코드·문구 복사 금지)
- **Orca:** 에이전트별 설정(기본 모델·생각 깊이·실행 방식), 작업 공간·worktree 기본값, 터미널·알림·키 설정, 사용량 표시, 프로필 단위 분리.
- **Cursor:** 설정을 주제별 페이지로 나눔(모델, Tab, 규칙, 기능, 개인정보), 탭 완성 켜기·끄기와 파일 제외, 규칙(프로젝트·사용자) 관리.
- **Zed:** `settings.json` 하나와 설정 화면이 같은 원본을 보는 구조, 설정 검색, 키맵 프리셋(VS Code·JetBrains·Vim 등), 첫 화면의 선택(테마·키맵·가져오기·AI 연결)과 언제든 다시 여는 환영 화면.
- **Pado 기존 것:** 레거시 `src/onboarding/Onboarding.tsx`·`importers.ts`(VS Code·Cursor·Windsurf 등 설정 가져오기)를 네이티브로 옮기기.

---

## 5. 열린 질문 (구현 전 결정 필요)

1. **(정함, 2026-11-19: 사용자가 설치한 경로만 연결, 로컬 제공자 우선 — M1 목표 동작 5 참고) Copilot 공식 언어 서버(`copilot-language-server`) 확보 경로:** 사용자가 이미 설치한 바이너리 경로를 지정하게 할지, 아니면 `cua-driver`처럼 버전·SHA-256을 고정하고 시스템 확인 창 승인 후 앱 데이터 폴더에 받게 할지(라이선스·배포 조건 확인 필요).
2. **`pado-editor::hunk` diff 구현 방식:** 외부 크레이트(`similar`, Apache-2.0)를 의존성에 추가할지, 의존성 최소화를 위해 100줄 안팎의 자체 Myers 줄 diff를 직접 작성할지.
3. **살아남는 터미널(`--pty-daemon`) 기본값:** 기본 꺼짐(1 프로세스 원칙 엄수)으로 두고 설정에서 켜게 할지, 아니면 터미널을 처음 열 때만 데몬을 지연 기동할지.
4. **`docs/features.md:288`("목표 모드") 및 `docs/comparison.md:17` 정리 시점:** ROADMAP 결정 및 네이티브 현황과 맞지 않는 문서를 W1 또는 W5 마무리 시점에 함께 갱신할지.
