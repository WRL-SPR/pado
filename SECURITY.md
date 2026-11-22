# 보안 정책

Pado의 보안 문제를 찾아 주셔서 고마워요. 사용자를 보호할 수 있도록 공개하기 전에 먼저 알려 주세요.

## 제보 방법

**공개 이슈, 토론, 풀 리퀘스트에는 올리지 마세요.** GitHub의 비공개 취약점 제보를 써 주세요.

1. 저장소의 [Security → Report a vulnerability](https://github.com/WRL-SPR/pado/security/advisories/new)를 열어요.
2. 다음을 적어 주세요.
   - 영향을 받는 버전(설정 → 일반 → 업데이트의 "지금 버전", 또는 MSI 파일 이름)과 Windows 버전
   - 무엇이 가능한지(예: 다른 Windows 사용자가 빌려준 로그인을 읽을 수 있다)와 그 전제 조건
   - 재현 단계, 가능하면 작은 재현 프로그램이나 폴더 구조
   - 로그나 충돌 보고서(데이터 폴더의 `crashes`). 비밀값은 가려져 있지만, 붙이기 전에 한 번 더 확인해 주세요.

한국어와 영어 모두 받아요. 제보 창이 열리지 않으면 내용 없이 "비공개로 보안 문제를 알리고 싶다"는 이슈만 열어 주세요. 비공개로 이어 갈 방법을 알려 드려요.

## 처리 과정

- 7일 안에 받았다고 답하고, 재현되는지와 심각도를 알려 드려요.
- 고치는 동안 진행 상황을 그 제보에서 나눠요. 고친 버전을 내기 전까지는 내용을 공개하지 않기를 부탁드려요.
- 고친 버전을 내면 GitHub Security Advisory로 공개하고, 원하시면 제보자 이름을 감사의 말에 적어요.
- Pado는 개인이 관리하는 무료 오픈소스라 현상금(bug bounty)은 없어요.

## 지원하는 버전

보안 수정은 **가장 최근 릴리스**에만 내요. 자동 업데이트(설정 → 일반 → 업데이트)로 최신 버전을 유지해 주세요.

| 버전 | 보안 수정 |
|---|---|
| 1.0.x (`1.0.0-rc.1` 포함) | 받아요 (가장 최근 릴리스로) |
| 1.0 이전의 개발 빌드, 예전 Tauri 화면 | 받지 않아요 |

## 범위

Pado는 Windows 데스크톱 앱이에요. 다음을 경계로 보고 있어요.

- **같은 PC의 다른 프로그램과 다른 Windows 사용자:** 관문·터미널 데몬의 로컬 연결, 작업 브라우저의 DevTools, 데이터 폴더의 파일, 빌려준 로그인.
- **남이 만든 입력:** 사용자가 연 폴더와 클론한 저장소(파일 이름 포함), 설치하는 스킬과 MCP 서버, 가져오는 VS Code 확장의 테마·스니펫, 웹 페이지, 업데이트 매니페스트.
- **비밀값:** Windows 자격 증명 관리자에 둔 값, 그리고 기록·원본 이벤트·충돌 보고서·AI 제공자에게 보내는 문맥에서 가려야 할 값.
- **오프라인 모드:** 켜져 있을 때 Pado 자신이 허용 목록 밖으로 연결하는 것.

다음은 범위 밖이에요.

- 에이전트가 사용자 권한의 셸로 할 수 있는 일. 에이전트는 사용자가 실행을 허락한 프로그램이에요(위험한 동작을 붙잡는 [검증 관문](docs/features.md#검증-관문)은 안전장치이지 격리 경계가 아니에요).
- 에이전트 프로그램 자체(Claude Code, Codex 등)와 AI 제공자, 언어 서버, MCP 서버의 취약점. 그 프로젝트에 알려 주세요.
- 관리자 권한이나 사용자 계정을 이미 가진 공격자.

## 지난 점검

공개 전에 두 번 점검했고, 찾은 것과 고친 것, 문서로만 남긴 낮은 위험 항목을 [docs/security-review-2026-11.md](docs/security-review-2026-11.md)에 적었어요. 설치 파일의 서명 방식은 [코드 서명 정책](docs/code-signing-policy.md)에, 업데이트 검증 방식은 [자동 업데이트](docs/updates.md)에 있어요.

---

## English

Please **do not** report security issues in public issues, discussions or pull requests. Use GitHub's private vulnerability reporting: [Security → Report a vulnerability](https://github.com/WRL-SPR/pado/security/advisories/new). If that form is not available, open an issue that only asks for a private channel, with no details. Include the affected version, your Windows version, what an attacker can do and under which conditions, and steps to reproduce. We acknowledge reports within 7 days, keep you updated in the advisory, and publish a GitHub Security Advisory once a fixed release is out. Only the latest release receives security fixes. There is no bug bounty. Earlier security reviews: [docs/security-review-2026-11.md](docs/security-review-2026-11.md).
