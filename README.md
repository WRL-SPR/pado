<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/pado-mark-dark.svg">
    <img src="brand/pado-mark-light.svg" width="100" alt="Pado 로고">
  </picture>
</p>

<h1 align="center">Pado · 파도</h1>

<p align="center"><strong>여러 AI 에이전트와 함께 만드는 가벼운 네이티브 코드 에디터</strong><br>Ride the flow · 흐름을 타는 코딩</p>

<p align="center">
  <a href="https://github.com/WRL-SPR/pado/actions/workflows/ci.yml"><img src="https://github.com/WRL-SPR/pado/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/WRL-SPR/pado/releases"><img src="https://img.shields.io/github/v/release/WRL-SPR/pado?include_prereleases&label=release&color=e68a5b" alt="최신 릴리스"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-526b77" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6" alt="Windows 10/11 x64">
  <img src="https://img.shields.io/badge/UI-Rust%20%2B%20GPUI-875f50" alt="Rust와 GPUI">
  <a href="README.en.md"><img src="https://img.shields.io/badge/Lang-English-1f6feb" alt="English"></a>
</p>

<p align="center">
  <a href="#설치">설치</a> · <a href="#빠른-시작">빠른 시작</a> · <a href="#기능">기능</a> · <a href="docs/features.md">기능 안내</a> · <a href="CHANGELOG.md">바뀐 것</a> · <a href="ROADMAP.md">로드맵</a> · <a href="CONTRIBUTING.md">기여</a> · <a href="README.en.md">English</a>
</p>

<!-- 촬영 목록 S1: 15초 데모 GIF(작업 맡기기 → 검증 보고서 → 멀티버퍼 수락). 준비되면 아래 스크린샷을 바꿔요. docs/images/SHOTLIST.md -->
<p align="center"><img src="docs/images/w10-multibuffer-review.png" width="900" alt="Pado 네이티브 창: 왼쪽 파일 트리, 가운데 편집기, 오른쪽 멀티버퍼 변경 검토에서 두 파일의 구역을 수락하거나 되돌리는 화면"></p>
<p align="center"><sub>에이전트가 바꾼 두 파일을 멀티버퍼 한 화면에서 구역마다 수락·되돌리기 하는 모습(Pado Ink 테마).</sub></p>

---

Pado는 코드 편집과 AI 에이전트 작업을 한 창에서 이어 주는 무료 오픈소스 에디터예요. 이미 쓰고 있는 Claude Code, Codex 같은 에이전트의 계정과 CLI를 그대로 쓰고, 에이전트가 바꾼 코드는 사람이 검토해서 받아들여요. 화면까지 Rust(GPUI)로 만든 네이티브 앱이라 창이 뜨기까지 약 0.4초, 전용 메모리는 보통 90~120MB예요([잰 값](ROADMAP.md#다시-잰-값-2026-11-15-같은-pc-기능이-들어간-네이티브-앱)).

**로컬 우선 · 여러 에이전트 · 사람이 통제하는 검토.** Windows와 한국어를 먼저 지원하고, 화면은 영어로도 바꿀 수 있어요. Pado 자체 서버와 텔레메트리는 없어요.

## 왜 Pado인가

- **에이전트끼리 비교:** 같은 일을 에이전트 2~3개에게 각자의 복사본(git worktree)에서 맡기고, 후보마다 테스트·위험 신호·교차 검토·바뀐 양·시간·토큰을 점수표로 견줘요.
- **다른 회사 에이전트의 교차 검토:** 한 에이전트가 만든 변경을 다른 회사의 에이전트(Claude Code ↔ Codex)에게 읽기 전용으로 검토시켜요.
- **검증 관문:** 에이전트 차례가 끝나면 위험 신호, 영향 범위, 저장소의 테스트, 교차 검토를 보고서 하나로 묶고 "먼저 볼 곳"을 짚어 줘요. 작업 브라우저의 위험한 동작(양식 제출, 결제·삭제 버튼, 비밀번호 입력)과 스킬·MCP 설치도 같은 관문에서 묻고 막아요. 사람의 승인을 대신하지는 않아요.
- **오프라인 모드:** 켜면 Pado가 스스로 여는 외부 연결을 모두 막고 이 PC와 허용한 사내 주소만 연결해요. 망분리 환경에서도 로컬 모델로 탭 완성과 OpenCode·Ollama 에이전트를 쓸 수 있어요.
- **가볍고 네이티브:** Electron이나 웹뷰 없이 GPUI로 그려요. 앱이 따로 띄우는 프로세스가 없어요.

## 지금 상태

Pado는 **`1.0.0-rc.1`(릴리스 후보)** 이에요. 혼자 만드는 프로젝트라, 쓰기 전에 다음을 알아 두세요.

- **Windows 10/11 x64만** 지원해요. macOS·Linux 판은 없어요.
- **아직 코드 서명이 없어요.** 설치할 때 SmartScreen 경고가 뜰 수 있어요. 정식 1.0부터 [SignPath Foundation](https://signpath.org/) 서명을 받을 예정이에요([코드 서명 정책](docs/code-signing-policy.md)).
- **없는 것:** 확장 실행(VS Code 확장에서는 테마와 스니펫만 가져와요), 디버거, 원격 개발(SSH·WSL·컨테이너), JetBrains·Vim 단축키.
- **사람이 확인 중인 것:** 한글 입력기 조합, 실제 마우스 조작, DPI 125%·150%, 강제 종료 뒤 터미널 재접속([검증표](docs/native-editor.md)).
- 오프라인 모드에서도 Claude Code·Codex 같은 에이전트 프로그램 자체의 연결은 Pado가 막을 수 없어요. 그런 에이전트로 시작하면 알려 줘요.

## 설치

1. [GitHub Releases](https://github.com/WRL-SPR/pado/releases)에서 `Pado-<버전>-x64.msi`를 받아요. 함께 올린 `SHA256SUMS.txt`로 파일을 확인할 수 있어요.
   ```powershell
   Get-FileHash .\Pado-1.0.0-rc.1-x64.msi -Algorithm SHA256
   ```
2. 받은 MSI를 실행해요. 관리자 권한 없이 `%LOCALAPPDATA%\Programs\Pado`에 설치되고 시작 메뉴, 탐색기의 "Open with Pado" 메뉴, 사용자 `PATH`(`pado` 명령)가 등록돼요.
3. SmartScreen이 "Windows의 PC 보호" 창을 띄우면, 해시를 확인한 뒤 **추가 정보 → 실행**을 눌러요.

- **필요한 것:** 에이전트를 쓰려면 그 에이전트의 CLI 설치와 로그인이 필요하고, 제공자와 모델에 따라 구독이나 API 요금이 들어요.
- **업데이트:** 하루 한 번 GitHub Releases의 **서명된 매니페스트**만 확인하고 상태 줄에 알려요. 내려받기와 설치는 각각 승인해야 진행돼요([자동 업데이트](docs/updates.md)).
- **제거:** Windows 설정 → 앱에서 제거해요. 데이터 폴더(`%LOCALAPPDATA%\dev.pado.app`)는 남으니 필요 없으면 직접 지워요.

## 빠른 시작

1. 에이전트 CLI를 설치하고 로그인해요. 예: `claude auth login`, `codex login`.
2. 프로젝트 폴더에서 Pado를 열어요: `pado C:\path\to\project`, 또는 탐색기에서 폴더를 오른쪽 클릭 → **Open with Pado**.
3. 첫 실행 안내(세 장)에서 언어·테마와 에이전트를 고르고, 처음이라면 **예제로 5분 체험**을 눌러 맡기기부터 검토까지 한 번 해 봐요. 차근차근 따라 하려면 [따라 해 보기](docs/tutorial.md)를 보세요.
4. 작업 화면에서 새 작업을 만들고 요청을 적어요. 입력창의 권한 단추로 읽기 전용·수정 허용을 고르고, 필요하면 **따로 복사본**이나 **함께 돌리기(비교)** 를 골라요.
5. 차례가 끝나면 검증 보고서의 "먼저 볼 곳"부터 보고, **멀티버퍼로 검토**에서 구역마다 수락·되돌리기 해요.

<!-- 촬영 목록 S2: 빠른 시작 4~5단계(작업 입력창 → 검증 보고서). docs/images/SHOTLIST.md -->

## 기능

| 영역 | 들어 있는 것 |
|---|---|
| 에이전트 | 여러 회사 에이전트를 한 창에서, 모델·생각 깊이 선택, 사용 한도 보기, 원본 이벤트 기록 |
| 작업 | 열린 폴더 / 따로 복사본(git worktree) / 함께 돌리기(비교), 세션 프로필, 차례마다 체크포인트와 차례 전체 되돌리기 |
| 검토 | 멀티버퍼에서 구역마다 수락·되돌리기·수정, 편집기 안 변경 표시, 바깥에서 바뀐 파일 알림 |
| 검증 관문 | 위험 신호, 영향 범위, 테스트 실행, 교차 검토, 브라우저 위험 동작·스킬·MCP 설치 검사 |
| pado-cli | 같은 판정을 창 없이 CI·다른 도구에서: `check`(AI 없이 git 변경 판정), `run`(에이전트 한 차례 + 판정), `review`(다른 회사 에이전트의 교차 검토, 요구사항 함께), `compare`(여러 에이전트에게 같은 일, 점수표로 순위만, 고르지 않음), `--scope`(범위 밖 변경은 사람 확인), JSON·NDJSON, 판정별 종료 코드. **`run`은 기본으로 지정한 폴더를 직접 고쳐요**(`--copy`, `--read-only` 있음)([pado-cli 안내](docs/pado-cli.md)) |
| 작업 브라우저 | 작업마다 따로 뜨는 Edge 창, 포트 없는 DevTools 파이프, 녹화와 재생 |
| MCP·스킬·마켓 | 스킬·MCP 서버 찾기와 설치 전 검사, 절차 라이브러리, 기억 저장소, 팀 작업판 MCP |
| 편집기 | 언어 서버(자동완성 목록, 인자 도움말, 정의·쓰는 곳, 진단), tree-sitter 구문 강조, VS Code 형식 스니펫, 찾기·바꾸기, git blame, 명령 팔레트, 여러 터미널 |
| 탭 완성 | 로컬 모델 우선(한 줄 채워 넣기, Zeta 2.1·Sweep 다음 편집), `Alt+\`로 ACP 에이전트에게 길게, 원격 제공자는 선택 보조([측정](docs/completion-eval.md)) |
| 해도 | 함수 중심 호출 그래프, 폴더 구조, 영향 범위([해도 엔진](docs/chart-engine.md)) |
| 세션 | 창을 다시 열면 폴더·탭·배치·대화 복구, 창을 닫아도 살아남는 터미널(선택) |
| 설정 | 한국어·영어 화면, 테마(Windows 밝게·어둡게 따르기), VS Code 확장의 테마·스니펫 가져오기, 오프라인 모드 |
| 설치 | 사용자별 MSI, minisign 서명 매니페스트 기반 자동 업데이트, 비밀값을 가린 충돌 보고서 |

처음이라면 [따라 해 보기](docs/tutorial.md)부터, 기능마다 무엇을 하고 어떻게 쓰는지는 [기능 안내](docs/features.md)에 있어요.

<!-- 촬영 목록 S3~S5: 비교 점수표, 검증 보고서, 오프라인 모드. 지금은 아래 기존 스크린샷을 써요. -->
<table>
  <tr>
    <td><img src="docs/images/f1-compare-scorecard-ko.png" alt="두 에이전트의 결과를 테스트·교차 검토·바뀐 양으로 견주는 비교 점수표"></td>
    <td><img src="docs/images/f1-tab-completion-ko.png" alt="편집기에서 회색 글자로 보이는 로컬 탭 완성 제안"></td>
  </tr>
  <tr>
    <td align="center"><sub>함께 돌리기(비교) 점수표</sub></td>
    <td align="center"><sub>로컬 우선 탭 완성</sub></td>
  </tr>
</table>

## 지원 에이전트

설치와 로그인은 각 회사의 공식 CLI가 해요. Pado는 로그인 정보를 따로 받거나 저장하지 않아요.

| 에이전트 | 연결 방식 | 쓰는 구독·모델 |
|---|---|---|
| Claude Code | 공식 CLI(JSON 스트림) | Claude 구독 또는 API 키 |
| Codex | 공식 CLI(`codex exec`) | ChatGPT 구독 또는 API 키 |
| Antigravity | ACP | Google 계정 |
| GitHub Copilot | OpenCode를 통해 ACP | Copilot 구독 |
| OpenCode | ACP | OpenCode 기본 무료 모델 또는 연결한 모델 |
| Ollama · LM Studio | OpenCode를 통해 ACP | 내 PC의 로컬 모델 |
| Hermes Agent | ACP(`hermes acp`) | Hermes에 연결한 제공자(Nous Portal, OpenRouter, API 키, 로컬 모델 등) |
| **직접 등록** | [ACP](https://agentclientprotocol.com/) | 그 에이전트가 정한 대로 |

Hermes Agent는 수정 허용 작업에서 작업 폴더 안의 수정을 묻지 않고(`.env`·`.git`·`.ssh` 같은 민감한 곳과 위험한 셸 명령은 물어요), **읽기 전용 작업과 교차 검토에는 쓸 수 없어요.** 읽기만 하는 모드(plan)가 없고, 위험하지 않다고 보는 셸 명령(`echo hi > out.txt` 같은)은 묻지 않고 실행해서 Pado가 읽기 전용을 지켜 줄 수 없기 때문이에요. 쓸 모델과 제공자는 `hermes model`로 Hermes에서 골라요.

ACP(Agent Client Protocol)를 말하는 에이전트라면 명령을 직접 등록해 쓸 수 있어요. 등록하는 명령은 Windows 확인 창에서 정확한 명령을 확인한 다음에만 추가돼요. 사용 요금과 지원 범위는 각 제공자의 조건을 따라요.

<sub>Claude, Codex, Antigravity, GitHub Copilot, OpenCode, Ollama, LM Studio, Hermes Agent 같은 에이전트의 이름과 로고는 각 회사(Anthropic, OpenAI, Google, GitHub, Nous Research 등)와 프로젝트의 상표예요. Pado는 이들과 제휴하거나 후원받는 관계가 아니고, 이름과 로고는 화면에서 에이전트를 구분하는 데만 써요. 앱의 에이전트 로고 그림은 Pado 관리자가 직접 그렸어요.</sub>

## 개인정보

- **텔레메트리가 없어요.** 사용 기록, 오류 보고, 분석 데이터를 어디에도 보내지 않아요. Pado 자체 서버도 없어요.
- 설정, 작업 기록, 기억, 충돌 보고서는 이 컴퓨터의 데이터 폴더(`%LOCALAPPDATA%\dev.pado.app`)에만 남아요. 비밀값은 Windows 자격 증명 관리자에 둬요.
- 코드는 사용자가 고른 AI 제공자에게만 가요. `.env`나 키 파일 같은 민감한 파일은 탭 완성으로 이 컴퓨터 밖에 보내지 않아요.
- Pado가 스스로 여는 연결은 사용자가 켠 기능(원격 제공자, 마켓, 언어 서버 받기, 하루 한 번의 업데이트 확인)뿐이고, 오프라인 모드에서는 모두 막혀요.

## 소스에서 빌드

Windows 10/11, Rust(`stable-x86_64-pc-windows-msvc`)와 MSVC 빌드 도구, Git, Node.js 20 이상이 필요해요. `npm run` 명령은 npm 패키지를 설치하지 않고 cargo를 불러요.

```powershell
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
| `cargo build --release -p pado-cli` | 명령줄 판정 엔진 `pado-cli.exe` 빌드 |
| `installer\build.ps1 -Exe <pado-native.exe>` | MSI 만들기(WiX v5 필요) |

`npm run` 명령은 긴 경로 문제를 피하려고 `%LOCALAPPDATA%\pado-native-target`에 빌드해요. 자세한 개발 규칙은 [기여 안내](CONTRIBUTING.md)에 있어요.

## 로드맵

자세한 방향과 우선순위는 [ROADMAP.md](ROADMAP.md)에 있어요. 가까운 일은 이래요.

- **1.0 공개:** 사람이 하는 남은 확인, 업데이트 서명 키 등록, `v1.0.0-rc.1` 사전 공개판, SignPath 코드 서명을 받은 `v1.0.0`.
- **검토 병목 줄이기:** 사람이 봐야 할 양을 줄이고 봐야 할 곳을 먼저 보여 주기, 제3의 에이전트가 비교 후보 판정.
- **제대로 된 병렬:** 여러 에이전트가 같은 저장소에서 부딪히지 않게 조율.
- **편집기 기본기와 작업 공간의 빈틈:** 남은 편집 기능, JetBrains·Vim 단축키.
- **나중에:** 자체 ACP 에이전트, 가벼운 자체 브라우저 엔진, 다른 운영체제.

## 문서

| 문서 | 내용 |
|---|---|
| [따라 해 보기](docs/tutorial.md) | 처음 5분부터 안전까지 아홉 장으로 따라 하기 |
| [기능 안내](docs/features.md) | 에이전트, 작업, 검토, 편집기, 설정 사용법 |
| [pado-cli](docs/pado-cli.md) | 화면 없는 판정 엔진: 명령, 보고서 JSON, 종료 코드 |
| [바뀐 것](CHANGELOG.md) | 버전별 변경 기록 |
| [자동 업데이트](docs/updates.md) | 업데이트 확인·검증·설치 방식 |
| [보안 정책](SECURITY.md) · [보안 점검](docs/security-review-2026-11.md) | 취약점 제보 방법과 공개 전 점검 결과 |
| [코드 서명 정책](docs/code-signing-policy.md) | 무엇을, 누가, 어디서 빌드해 서명하는지 |
| [네이티브 검증표](docs/native-editor.md) | 기능별 구현·검증 기록과 남은 확인 |
| [프로젝트 비교](docs/comparison.md) | 다른 개발 도구와의 비교 및 출처 |

## 기여하기

버그 제보, 사용 경험, 문서와 코드 기여를 환영해요. [이슈 템플릿](https://github.com/WRL-SPR/pado/issues/new/choose)으로 알려 주시고, 코드 기여 전에는 [기여 안내](CONTRIBUTING.md)와 [행동 강령](CODE_OF_CONDUCT.md)을 읽어 주세요. 커밋에는 DCO 서명(`git commit -s`)이 필요해요. 보안 문제는 [보안 정책](SECURITY.md)을 따라 비공개로 알려 주세요.

## 라이선스

[MIT 라이선스](LICENSE)로 배포해요. 단, Pado 이름과 로고는 라이선스에 들어가지 않고 별도의 [브랜드 정책](brand/README.md)을 따라요. 함께 들어간 오픈소스와 그 라이선스는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에 있어요. 에이전트 이름과 로고는 각 회사의 상표이고 Pado와 제휴 관계가 없어요([지원 에이전트](#지원-에이전트)).
