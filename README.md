<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/pado-mark-dark.svg">
    <img src="brand/pado-mark-light.svg" width="100" alt="Pado 로고">
  </picture>
</p>

<h1 align="center">Pado · 파도</h1>

<p align="center"><strong>여러 AI 에이전트와 함께 만드는 가벼운 네이티브 코드 에디터</strong><br>Ride the flow · 흐름을 타는 코딩</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-526b77" alt="GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/version-1.0.0--rc.1-e68a5b" alt="1.0.0-rc.1">
  <img src="https://img.shields.io/badge/UI-Rust%20%2B%20GPUI-875f50" alt="Rust와 GPUI">
</p>

<p align="center">
  <a href="#설치">설치</a> · <a href="#주요-기능">주요 기능</a> · <a href="docs/features.md">기능 안내</a> · <a href="CHANGELOG.md">바뀐 것</a> · <a href="ROADMAP.md">로드맵</a> · <a href="#english">English</a>
</p>

<p align="center"><img src="docs/images/w10-multibuffer-review.png" width="900" alt="Pado 네이티브 창: 왼쪽 파일 트리, 가운데 편집기, 오른쪽 멀티버퍼 변경 검토에서 두 파일의 구역을 수락하거나 되돌리는 화면"></p>
<p align="center"><sub>에이전트가 바꾼 두 파일을 멀티버퍼 한 화면에서 구역마다 수락·되돌리기 하는 모습(Pado Ink 테마).</sub></p>

---

Pado는 코드 편집과 AI 에이전트 작업을 한 창에서 이어 주는 무료 오픈소스 에디터예요. 화면까지 Rust(GPUI)로 만든 네이티브 앱이라, 창이 뜨기까지 약 0.4초, 전용 메모리는 보통 90~120MB이고 앱이 따로 띄우는 프로세스가 없어요. 이미 쓰고 있는 Claude Code, Codex 같은 에이전트의 계정과 CLI를 그대로 쓰며, 사용 요금과 지원 범위는 각 제공자의 조건을 따라요.

**로컬 우선 · 여러 에이전트 · 사람이 통제하는 검토**

Windows와 한국어를 먼저 지원해요. 화면은 한국어와 영어로 바꿀 수 있어요. Pado 자체 서버와 텔레메트리는 없어요. 외부 AI 제공자를 쓰면 요청과 필요한 문맥이 그 제공자에 전달돼요.

## 작업 흐름

![프로젝트 열기, 작업 맡기기, 결과 검토로 이어지는 Pado 작업 흐름](docs/images/pado-workflow.svg)

## 주요 기능

### 여러 에이전트

Claude Code, Codex, Antigravity, GitHub Copilot(OpenCode), OpenCode, Ollama·LM Studio, 직접 등록한 ACP 에이전트와 함께 일해요. 작업을 열린 폴더에서 바로 하거나, 따로 쓰는 복사본(git worktree)에 맡기거나, 여러 에이전트에게 같은 일을 맡겨 **비교**할 수 있어요. 비교는 후보마다 테스트와 교차 검토를 스스로 돌리고 점수표로 보여 줘요. 세션 보드와 작업판에서 여러 세션의 상태와 할 일을 한눈에 보고, 조정자 에이전트는 팀 MCP로 작업판을 직접 쓸 수 있어요.

### 검증 관문

에이전트 차례가 끝나면 위험 신호 검사, 영향 범위, 저장소의 테스트, 다른 회사 에이전트의 교차 검토를 한 보고서로 묶어요. 보고서의 "먼저 볼 곳"을 누르면 그 줄로 바로 가요. 작업 브라우저의 위험한 동작(양식 제출, 결제·삭제 버튼, 비밀번호 입력, 처음 보는 사이트)과 스킬·MCP 설치도 같은 관문에서 묻고 막아요. 사람의 승인을 대신하지 않고, 무엇을 먼저 볼지 정해 줘요.

### 멀티버퍼 검토

차례 하나에서 바뀐 여러 파일의 구역(hunk)을 한 화면에 모아 구역마다 **수락**·**되돌리기** 해요. 편집기 안에서도 추가·삭제된 줄이 그대로 보여요. 다른 에이전트나 바깥에서 파일이 바뀌면 알려 주고, 차례 전체를 한 번에 되돌릴 수도 있어요.

### 로컬 우선 탭 완성

탭 완성은 키를 칠 때마다 묻기 때문에 무제한인 로컬 모델을 먼저 쓰고, Copilot 같은 원격 제공자는 사용자가 고른 보조로 둬요. 한도에 닿은 제공자는 건너뛰고 다음 제공자로 넘어가요. 제공자를 하나도 정하지 않으면 네트워크도 프로세스도 쓰지 않아요.

| 단계 | 언제 | 추천 | 실측 (2026-11-20, RTX 3080, 188문제) |
|---|---|---|---|
| 1. 치는 동안 한 줄 | 350ms 멈추면 | Qwen2.5-Coder 1.5B, 채워 넣기 | 첫 줄 정답 48.4%, 한 줄 0.11초, VRAM 2~3GB |
| 2. 멈췄을 때 다음 편집 | 편집 뒤 멈추면 | Zeta 2.1 (GPU 8GB 이상) 또는 Sweep 1.5B | Zeta 54.8%·약 1.3초·VRAM 약 7GB, Sweep 48.9%·약 1.1초 |
| 3. 더 길게 | `Alt+\`를 누를 때만 | 작업에 고른 ACP 에이전트 | 첫 28초, 같은 대화로 이어 물으면 5~6초 |

Tab 전체, `Ctrl+→` 한 단어, `Ctrl+↓` 한 줄씩 받아들이고 `Esc`로 버려요. `.env`나 키 파일 같은 민감한 파일은 이 컴퓨터 밖의 제공자에 보내지 않아요. 측정 방법과 전체 표는 [인라인 완성 측정](docs/completion-eval.md)에 있어요.

### 편집기 기본기

언어 서버의 **자동완성 목록**과 인자 도움말, 정의로 이동, 쓰는 곳 찾기, 진단을 써요. 없는 언어 서버는 버전과 해시를 고정해 설치하도록 안내해요. VS Code 형식의 **스니펫**을 Tab으로 펼치고(여러 커서로 자리 채우기), VS Code 확장에서 테마와 스니펫만 가져올 수 있어요(확장의 코드는 실행하지 않아요). 파일·폴더 찾기와 바꾸기, 줄마다 누가 바꿨는지(git blame), 여러 개의 터미널도 있어요.

### 세션 복구

창을 닫았다 다시 열면 열려 있던 폴더, 탭, 배치, 작업 대화가 돌아와요. `pado.terminal.keepAlive`를 켜면 터미널이 창을 닫아도 살아 있다가 다시 붙어요.

### 오프라인 모드와 한·영 화면

설정 → 일반에서 **오프라인 모드**를 켜면 Pado가 스스로 여는 외부 연결(원격 AI 제공자, 마켓, 언어 서버 받기, 업데이트 확인)을 모두 막고, 이 PC와 사용자가 적은 사내 주소만 연결해요. 망분리 환경에서도 로컬 모델로 탭 완성과 OpenCode·Ollama 에이전트를 쓸 수 있어요. 화면 언어는 첫 실행 안내나 설정에서 한국어·영어 중에 골라요.

### 설치 파일과 자동 업데이트

사용자별로 설치하는 MSI라 관리자 권한이 필요 없어요. 새 버전은 GitHub Releases에 올린 **서명된 매니페스트**로만 알아보고, 상태 줄에 배지로 알려 줘요. 내려받기와 설치는 사용자가 각각 승인해야 진행돼요. 자세한 동작은 [자동 업데이트](docs/updates.md)에 있어요.

자세한 기능 설명은 [기능 안내](docs/features.md)를 보세요.

## 설치

1. [GitHub Releases](https://github.com/WRL-SPR/pado/releases)에서 `Pado-<버전>-x64.msi`를 받아요. 함께 올린 `SHA256SUMS.txt`로 파일을 확인할 수 있어요.
2. 받은 MSI를 실행해요. `%LOCALAPPDATA%\Programs\Pado`에 설치되고 시작 메뉴, 탐색기의 "Open with Pado" 메뉴, 사용자 `PATH`(`pado` 명령)가 등록돼요.
3. 처음 실행하면 첫 실행 안내에서 언어, 테마, 기본 에이전트, 탭 완성 제공자를 고를 수 있어요.

> **아직 코드 서명이 없어요.** `1.0.0-rc.1`은 서명하지 않은 사전 공개판이라 Windows SmartScreen이 "Windows의 PC 보호" 창을 띄울 수 있어요. 받은 파일의 SHA-256이 릴리스의 `SHA256SUMS.txt`와 같은지 확인한 뒤 **추가 정보 → 실행**을 누르면 설치돼요. 정식 1.0부터는 [SignPath Foundation](https://signpath.org/)의 무료 오픈소스 코드 서명을 받을 예정이에요([코드 서명 정책](docs/code-signing-policy.md)).

- **필요한 것:** Windows 10/11 x64. 에이전트를 쓰려면 그 에이전트의 CLI 설치와 로그인이 필요하고, 제공자와 모델에 따라 구독이나 API 요금이 들어요.
- **제거:** Windows 설정 → 앱에서 Pado를 제거해요. 설정과 작업 기록이 든 데이터 폴더(`%LOCALAPPDATA%\dev.pado.app`)는 남겨 두니, 필요 없으면 직접 지워요.
- **문제가 생기면:** 비정상 종료되면 다음 실행 때 보고서를 보여 주고 복사할 수 있어요(데이터 폴더의 `crashes`, 비밀값은 가려져요). [이슈](https://github.com/WRL-SPR/pado/issues/new/choose)에 붙여 주세요. 보안 문제는 [보안 정책](SECURITY.md)을 따라 비공개로 알려 주세요.

## 소스에서 빌드

Windows 10/11, Rust(`stable-x86_64-pc-windows-msvc`)와 MSVC 빌드 도구, Git, Node.js 20 이상이 필요해요. `npm run` 명령은 npm 패키지를 설치하지 않고 cargo를 불러요.

```bash
git clone https://github.com/WRL-SPR/pado.git
cd pado
npm run dev -- C:/path/to/project
```

| 명령 | 용도 |
|---|---|
| `npm run dev` | 네이티브 앱을 개발 빌드로 실행 |
| `npm run build` | 릴리스 빌드 |
| `npm run test:native` | 네이티브 앱 검사 |
| `cargo test --release --workspace` | 모든 크레이트 테스트 |
| `installer\build.ps1 -Exe <pado-native.exe>` | MSI 만들기(WiX v5 필요) |

`npm run` 명령은 긴 경로 문제를 피하려고 `%LOCALAPPDATA%\pado-native-target`에 빌드해요. cargo를 직접 부를 때도 `CARGO_TARGET_DIR`을 짧은 경로로 두기를 권해요. 자세한 개발 규칙은 [기여 안내](CONTRIBUTING.md)에 있어요.

## 개인정보

- **텔레메트리가 없어요.** Pado는 사용 기록, 오류 보고, 분석 데이터를 어디에도 보내지 않아요. Pado 자체 서버도 없어요.
- 설정, 작업 기록, 기억, 충돌 보고서는 이 컴퓨터의 데이터 폴더(`%LOCALAPPDATA%\dev.pado.app`)에만 남아요. 비밀값은 Windows 자격 증명 관리자에 둬요.
- 코드는 사용자가 고른 AI 제공자에게만 가요. 탭 완성 수락률 같은 통계도 이 컴퓨터에만 둬요.
- Pado가 스스로 여는 연결은 사용자가 켠 기능(원격 제공자, 마켓, 언어 서버 받기, 하루 한 번의 업데이트 확인)뿐이고, **오프라인 모드**에서는 모두 막혀요. 에이전트 프로그램 자체(Claude Code, Codex 등)의 연결은 Pado가 막을 수 없어서, 오프라인 모드에서 그런 에이전트로 작업을 시작하면 알려 줘요.

## 문서

| 문서 | 내용 |
|---|---|
| [기능 안내](docs/features.md) | 에이전트, 작업, 검토, 편집기, 설정 사용법 |
| [바뀐 것](CHANGELOG.md) | 버전별 변경 기록 |
| [자동 업데이트](docs/updates.md) | 업데이트 확인·검증·설치 방식 |
| [보안 정책](SECURITY.md) · [보안 점검](docs/security-review-2026-11.md) | 취약점 제보 방법과 공개 전 점검 결과 |
| [코드 서명 정책](docs/code-signing-policy.md) | 무엇을, 누가, 어디서 빌드해 서명하는지 |
| [네이티브 검증표](docs/native-editor.md) | 기능별 구현·검증 기록과 남은 확인 |
| [로드맵](ROADMAP.md) | 개발 방향과 우선순위 |
| [프로젝트 비교](docs/comparison.md) | 다른 개발 도구와의 비교 및 출처 |
| [기여 안내](CONTRIBUTING.md) | 개발 규칙과 기여 방법 |

## 기여하기

버그 제보, 사용 경험, 문서와 코드 기여를 환영해요. [이슈 템플릿](https://github.com/WRL-SPR/pado/issues/new/choose)으로 알려 주시고, 코드 기여 전에는 [기여 안내](CONTRIBUTING.md)를 읽어 주세요. 커밋에는 DCO 서명(`git commit -s`)이 필요해요.

## 라이선스

앱 본체는 [GPL-3.0-or-later](LICENSE)로 배포해요. 기본 테마는 [MIT](crates/pado-native/assets/themes/LICENSE), Pado 이름과 로고는 별도의 [브랜드 정책](brand/README.md)을 따라요. 사용한 오픈소스는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에서 확인할 수 있어요.

---

## English

**Pado** is a free, open-source, native code editor for Windows that lets several AI coding agents work side by side while you stay in control of what lands in your code. The whole UI is Rust (GPUI): the window opens in about 0.4 s, typically uses 90–120 MB of private memory, and starts no helper processes of its own.

- **Many agents:** Claude Code, Codex, Antigravity, GitHub Copilot (through OpenCode), OpenCode, Ollama/LM Studio and any ACP agent, using the accounts and CLIs you already have. Run a task in your folder, in its own git worktree, or compare several agents on the same task with an automatic test and cross-review scorecard.
- **Verification gate:** when an agent's turn ends, risk signals, impact range, your test command and a cross-review by another vendor's agent are gathered into one report that points at what to look at first. Risky browser actions and skill/MCP installs go through the same gate.
- **Multibuffer review:** accept or revert each hunk across every changed file on one screen.
- **Local-first tab completion:** typing-speed single-line completion from a local 1.5B model, next-edit prediction with Zeta 2.1 or Sweep when you pause, and longer completions from an ACP agent on `Alt+\`. Remote providers such as Copilot are optional fallbacks.
- **Editor basics:** language-server completion list and signature help, VS Code-style snippets, themes and snippets imported from VS Code extensions (no extension code runs), session and terminal recovery.
- **Privacy:** no telemetry and no Pado server. An offline mode blocks every connection Pado itself opens except this PC and the addresses you allow. Korean and English UI.

**Install:** download `Pado-<version>-x64.msi` from [Releases](https://github.com/WRL-SPR/pado/releases). It installs per user, without admin rights. `1.0.0-rc.1` is not code-signed yet, so SmartScreen may warn you: check the file against `SHA256SUMS.txt`, then choose **More info → Run anyway**. Signing through SignPath Foundation is planned for 1.0 ([policy](docs/code-signing-policy.md)). Updates come only through a signed manifest and install only after you agree twice.

**Build from source:** Windows 10/11, Rust (MSVC toolchain), Git and Node.js 20+, then `npm run dev -- C:/path/to/project`. See [CONTRIBUTING.md](CONTRIBUTING.md). Report security issues privately as described in [SECURITY.md](SECURITY.md). Licensed under GPL-3.0-or-later.
