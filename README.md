<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/pado-mark-dark.svg">
    <img src="brand/pado-mark-light.svg" width="96" height="96" alt="Pado 로고">
  </picture>
</p>

<h1 align="center">Pado (파도)</h1>

<p align="center"><b>내 구독 그대로, 내 PC 안에서. 여러 AI를 안전하게 함께 부리는 한국어 코드 에디터</b></p>

<p align="center">흐름을 타는 코딩 · Ride the flow</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="라이선스: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platform-Windows-0078D6" alt="플랫폼: Windows">
  <img src="https://img.shields.io/badge/status-개발%20중-orange" alt="상태: 개발 중">
  <img src="https://img.shields.io/badge/built%20with-Tauri%202%20·%20React%20·%20Monaco-24C8DB" alt="Tauri 2, React, Monaco로 만듦">
  <img src="https://img.shields.io/badge/telemetry-없음-brightgreen" alt="텔레메트리 없음">
</p>

<p align="center"><img src="docs/images/pado-main.png" alt="Pado 작업 화면: 왼쪽은 에이전트에게 맡긴 작업, 오른쪽은 에이전트가 바꾼 곳을 편집기 안에서 블록마다 수락·되돌리기 하는 모습" width="900"></p>

## 목차

- [Pado는 무엇인가요](#pado는-무엇인가요)
- [주요 기능](#주요-기능)
- [다른 에디터와 비교](#다른-에디터와-비교)
- [설치](#설치)
- [사용법](#사용법)
- [앞으로 추가될 예정](#앞으로-추가될-예정)
- [자주 묻는 질문](#자주-묻는-질문)
- [기여](#기여)
- [라이선스](#라이선스)

## Pado는 무엇인가요

Pado는 **이미 쓰고 있는 AI 구독**(Claude, ChatGPT, Google, GitHub Copilot)을 각 회사의 공식 CLI로 그대로 쓰는 코드 에디터예요. 에디터 구독을 하나 더 늘릴 필요가 없어요.

Cursor나 Zed와 자동완성으로 겨루지 않아요. 대신 이런 데 집중해요.

- **여러 회사의 에이전트를 함께:** 같은 일을 여러 에이전트에게 맡겨 비교하고, 서로의 변경을 검토시켜요.
- **안전:** 에이전트의 코드 변경, 설치하는 스킬·MCP·확장, 브라우저에서의 결제·삭제·제출 같은 동작을 한 곳(검증 관문)에서 검사하고, 위험하면 먼저 물어요.
- **내 PC 안에서:** 텔레메트리도, Pado 서버도 없어요. 코드와 키는 내 PC와 AI 회사 사이만 오가요.
- **한국어 우선, Windows 우선**

## 주요 기능

지금 Pado에 들어 있는 기능이에요. 기능마다 동작 방식과 사용법은 **[기능 안내(docs/features.md)](docs/features.md)**에 자세히 있어요.

| 기능 | 한 줄 설명 |
|---|---|
| [에이전트](docs/features.md#에이전트) | Claude Code, Codex, Antigravity, GitHub Copilot, OpenCode, Ollama·LM Studio 로컬 모델, 직접 등록한 ACP 에이전트 |
| [작업 모드](docs/features.md#작업과-작업-모드) | 빠른 수정, 계획 후 구현, 계획만, 맡기기(별도 복사본), 비교(여러 에이전트) |
| [변경 검토](docs/features.md#변경-검토) | 편집기 안에서 블록마다 수락·되돌리기, 차례마다 체크포인트와 "이 시점으로 되돌리기" |
| [검증 관문](docs/features.md#검증-관문) | 차례가 끝나면 위험 신호·영향 범위·테스트, 다른 회사 에이전트의 교차 검토, 위험한 브라우저 동작 전에 묻기 |
| [Pado 브라우저](docs/features.md#pado-브라우저) | 작업마다 프로필이 따로인 내장 브라우저, 가벼운 모드, 사이트별 로그인 빌려주기 |
| [흐름](docs/features.md#흐름-녹화와-재생) | 에이전트의 브라우저 동작을 저장하고 AI 없이 재생, 단계마다 관문 검사 |
| [MCP·스킬·마켓](docs/features.md#mcp-서버-스킬-마켓) | 한 번 등록하면 모든 에이전트가 함께 쓰기, 설치 전 검사, 버전 고정 |
| [절차 라이브러리](docs/features.md#절차-라이브러리와-역할) | 스킬·역할·흐름을 SKILL.md 하나로, 버전 비교와 되살리기 |
| [기억 저장소](docs/features.md#기억-저장소) | 프로젝트·사이트·작업 메모를 로컬 마크다운으로, 모든 에이전트가 MCP로 공유 |
| [해도와 영향 범위](docs/features.md#해도와-영향-범위) | 바뀐 함수와 그 함수를 부르는 곳, 호출 그래프 색인 |
| [편집기](docs/features.md#편집기) | VS Code 서비스 위의 Monaco, 실제 언어 서버, Open VSX 확장, 줄마다 git blame(에이전트 커밋 표시) |
| [세션 보드·프로필](docs/features.md#세션-보드와-세션-프로필) | 모든 세션을 한눈에, 고른 세션이나 @번호로 명령 보내기, 세션별 토큰, 에이전트·모델·위치·환경 변수를 묶은 프로필, 할 일을 세션에 넘기고 Pado가 검사해 끝내는 작업판 |
| [설정·테마·가져오기](docs/features.md#설정-테마-가져오기) | VS Code 설정 체계, Pado Ink·Pado Paper, VS Code·Cursor·Windsurf 등에서 설정 가져오기 |

## 다른 에디터와 비교

자세한 표와 설명, 출처는 **[다른 에디터와 비교(docs/comparison.md)](docs/comparison.md)**에 있어요. 2026년 11월 9일에 각 제품의 공식 페이지로 확인했고, 확인하지 못한 칸은 따로 표시했어요.

| | Pado | VS Code + Copilot | Cursor | Windsurf | Zed | JetBrains |
|---|---|---|---|---|---|---|
| 이미 쓰는 구독으로 그 회사 에이전트 | ✅ | △ | ❓ | ❓ | △ | ✅ |
| 여러 회사 에이전트를 한 에디터에서 | ✅ | ✅ | △ | △ | ✅ | ✅ |
| 같은 일을 여러 에이전트에게 맡겨 비교 | ✅ | ❓ | △ | ❓ | ❓ | ❓ |
| 에디터 안 브라우저를 에이전트가 조작, 위험 동작 전에 묻기 | ✅ | ❓ | ❓ | ❓ | ❌ | ❓ |
| 텔레메트리 없음 | ✅ | ❌‡ | ❓ | ❓ | ❓ | ❓ |
| macOS·Linux | ❌ 아직 | ✅‡ | ✅‡ | ✅‡ | ✅‡ | ✅‡ |

✅ 있음 · △ 일부 또는 조건부 · ❌ 없음 · ❓ 공식 자료로 확인하지 못함 · ‡ 널리 알려진 내용이지만 이번에 다시 확인하지 못함

## 설치

아직 공개 설치 파일은 없어요. 지금은 소스에서 빌드해서 써요. 서명된 설치 파일과 자동 업데이트는 [로드맵](ROADMAP.md)에 있어요.

**필요한 것:** Windows 10·11, Node.js 20 이상, Rust(MSVC 도구 모음), WebView2(Windows 11에는 기본으로 있어요), git

```bash
git clone <이 저장소 주소>
cd pado
npm install
npm run dev
```

기본 개발 화면은 Rust 네이티브예요. `npm run test:native`로 검사하고 `npm run build`로 빌드해요. 기존 Tauri 화면은 `npm run dev:legacy`로 열어요. 기능 이식 범위와 미검증 항목은 [네이티브 검증표](docs/native-editor.md)에 있어요.

네이티브 실행 스크립트는 Windows에서 MSVC와 짧은 빌드 경로를 선택해요. 기존 Tauri 빌드는 경로 길이 제한을 피하려면 `src-tauri/.cargo/config.toml`에 다음을 넣어요(저장소에는 넣지 않아요).

```toml
[build]
target-dir = "C:/pado-target"
```

AI 에이전트는 Pado가 처음 설정에서 각 회사의 공식 CLI로 설치해요. 로그인도 그 CLI로 해요.

## 사용법

### 1. 처음 설정

처음 켜면 "Pado 처음 설정" 화면이 나와요(Enter로 다음, Esc로 건너뛰기).

1. **색:** 어두운 Pado Ink, 밝은 Pado Paper, 또는 Windows 설정 따라가기
2. **단축키:** VS Code 방식 그대로예요. JetBrains·Vim 방식은 아직 준비 중이에요.
3. **설정 가져오기:** 이 PC의 VS Code, Cursor, Windsurf, Kiro, Trae, VSCodium 등에서 설정과 확장을 가져와요.
4. **함께할 AI:** 고른 에이전트의 공식 CLI를 설치하고, 그 회사 계정으로 로그인해요. Pado는 로그인 정보를 따로 받거나 저장하지 않아요.
5. **폴더 열기**

### 2. 일 맡기기

1. **새 작업**(Ctrl+Shift+L)을 누르고 할 일을 말로 적어요.
2. 입력창의 모드 메뉴에서 일하는 방식을 골라요.

   | 모드 | 하는 일 |
   |---|---|
   | 빠른 수정 | 묻지 않고 파일을 바로 고쳐요 |
   | 계획 후 구현 | 바꾸기 전에 계획을 보여 주고 물어봐요 (기본) |
   | 계획만 | 아무것도 바꾸지 않아요 |
   | 맡기기 | 따로 쓰는 복사본(git worktree)에서 끝까지 해요 |
   | 비교 | 여러 에이전트에게 같은 일을 맡기고 결과를 비교해요 |

3. 모델 선택기에서 에이전트, 모델, 생각 깊이를 골라요.
4. 진행 중에는 계획 체크리스트와 바뀐 파일이 보여요. **멈추기**로 언제든 멈추고, **이 시점으로 되돌리기**로 그 뒤의 변경을 모두 되돌려요.

### 3. 바뀐 코드 검토하기

- 에이전트가 바꾼 곳은 편집기 안에 바로 표시돼요. 추가된 줄은 색이 칠해지고, 지워진 줄은 원래 자리 위에 보여요.
- 블록마다 **수락**이나 **되돌리기**를 누르고, 파일 단위로 **모두 수락**·**모두 되돌리기**도 할 수 있어요.
- 차례가 끝나면 대화에 관문 보고서가 붙어요. 위험 신호, 영향 범위, 테스트 결과를 보고, 다른 회사 에이전트에게 교차 검토를 맡길 수 있어요.
- 위험한 동작은 **허락 요청**으로 멈추고, 내가 허락해야 계속돼요.

### 4. Pado 브라우저

- **에이전트 연결** 화면에서 브라우저를 켜면, 작업 화면 오른쪽에서 대화와 나란히 그 작업의 브라우저를 볼 수 있어요.
- 주소창에 개발 서버 주소(예: `localhost:5173`)를 넣거나, 에이전트에게 "페이지를 열어서 확인해 줘"라고 맡겨요.
- 에이전트가 한 브라우저 동작은 **흐름으로 저장**하고, 다음부터는 **흐름 실행**으로 AI 없이 다시 돌려요. 화면을 볼 필요가 없으면 **보지 않고 실행 (가벼운 모드)**을 켜요.
- 로그인이 필요한 사이트는 주소창 옆 열쇠 버튼에서 **개인 브라우저에서 로그인**한 다음 **빌려주기**를 눌러요. 다 쓰면 **돌려받기**를 눌러요.

### 5. 편집기

- 커서가 있는 줄 끝에 그 줄을 마지막으로 바꾼 사람과 커밋이 흐리게 보여요. 마우스를 올리면 커밋 전체가 떠요. 에이전트가 함께 쓴 커밋은 "Claude와 함께"처럼 표시돼요.
- **에이전트 연결** 화면에서 MCP 서버, 스킬, 기억을 관리해요. 여기서 연결한 것은 모든 에이전트가 함께 써요.

### 자주 쓰는 단축키

| 하는 일 | 단축키 |
|---|---|
| 새 작업 | Ctrl+Shift+L |
| 파일 찾기 | Ctrl+P |
| 탐색기 | Ctrl+B |
| 저장 | Ctrl+S |
| 설정 | Ctrl+, |
| 정의로 이동 | F12 |
| 이름 바꾸기 | F2 |
| 터미널 | Ctrl+` |
| 브라우저 주소창·새 탭·탭 닫기 | Ctrl+L · Ctrl+T · Ctrl+W |

## 앞으로 추가될 예정

아직 Pado에 없는 기능이에요. 전체 계획은 [ROADMAP.md](ROADMAP.md)에 있어요.

- **작업판 협업 다음 단계:** 지금은 사용자가 작업판의 일을 세션에 넘겨요. 다음은 조정자 세션이 팀 MCP로 작업판을 쓰고, Pado가 필요할 때만 세션을 깨워요. ([설계](docs/multi-session-plan.md))
- **코드 모드 다음 단계:** 재생이 실패하면 실패한 단계만 고치기, 토큰 사용량 비교
- **목표 모드:** 코딩이 아닌 목표를 계획 → 실행 → 보고로 맡기기
- **여러 커서로 컴퓨터 사용:** 에이전트마다 자기 커서로 데스크톱 앱 조작
- **로컬·오프라인(망분리) 모드, 자체 에이전트**
- **Pado 자체 브라우저 엔진**([계획](docs/pado-engine-plan.md))
- **JetBrains·Vim 단축키, 서명된 설치 파일과 자동 업데이트, macOS·Linux**

## 자주 묻는 질문

**돈이 드나요?**
Pado는 무료예요(GPL-3.0). AI 사용료는 각 회사의 구독이나 API 요금으로 내요. Pado가 따로 받는 돈은 없어요.

**어떤 구독이 필요해요?**
하나만 있어도 돼요. Claude, ChatGPT, Google, GitHub Copilot 중 하나의 구독이 있거나, Ollama·LM Studio로 로컬 모델을 써도 돼요.

**내 코드가 Pado 서버로 가나요?**
아니요. Pado 서버는 없어요. 코드는 내가 고른 에이전트를 통해 그 AI 회사로만 가요. 텔레메트리도 없어요.

**에이전트가 마음대로 결제하거나 지울 수 있나요?**
Pado 브라우저에서의 양식 제출, 결제·삭제·전송 버튼, 비밀번호 입력, 파일 올리기는 검증 관문이 먼저 붙잡고 물어요. 로그인을 빌려준 사이트에서는 늘 물어요.

**VS Code 확장을 쓸 수 있나요?**
Open VSX에 있는 확장을 쓸 수 있어요. 웹 확장은 완전히 돌고, Node 전용 확장은 문법·테마·스니펫 같은 선언 부분만 써요. Microsoft 마켓에만 있는 확장은 아직 못 써요.

**macOS나 Linux에서 되나요?**
아직 Windows만 지원해요.

**이름이 왜 파도예요?**
에이전트들과 함께 흐름을 타며 코딩한다는 뜻이에요. 로고는 두 물결이 P를 이루고, 오른쪽 아래의 주홍 낙관은 에디터의 블록 커서를 닮았어요.

## 기여

기여를 환영해요. 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 봐 주세요. 사용한 오픈소스 목록은 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에 있어요.

## 라이선스

| 무엇 | 라이선스 |
|---|---|
| 앱 본체 (`src/`, `src-tauri/`, `scripts/` 등, 아래 예외 제외) | [GPL-3.0-or-later](LICENSE) |
| 기본 테마 `src/themes/` (Pado Ink, Pado Paper) | [MIT](src/themes/LICENSE) |
| 확장 SDK, 확장 예제 (앞으로 추가) | MIT (각 폴더의 LICENSE) |
| 이름 "Pado"와 로고 `brand/` | 모든 권리 보유. 라이선스 대상이 아니에요. [brand/README.md](brand/README.md) 참고 |

코드를 고쳐서 배포하는 건 GPL-3.0에 따라 자유롭지만, 고친 버전을 "Pado"라는 이름이나 Pado 로고로 내놓을 수는 없어요.
