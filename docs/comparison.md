# 다른 에디터와 비교

Pado를 VS Code(+GitHub Copilot), Cursor, Windsurf, Zed, JetBrains IDE와 비교해요.

- **확인한 날:** 2026년 11월 9일. 각 제품의 공식 페이지를 먼저 봤고, 공식 페이지에 없는 내용은 그렇다고 표시했어요.
- **표시:** ✅ 있음 · △ 일부 또는 조건부 · ❌ 없음 · ❓ 공식 자료로 확인하지 못함 · ‡ 널리 알려진 내용이지만 이번에 공식 자료로 다시 확인하지 못함
- AI 도구는 빨리 바뀌어요. 가격과 요금제는 각 제품의 공식 페이지를 다시 확인해 주세요.

## 한눈에 보기

| | Pado | VS Code + Copilot | Cursor | Windsurf | Zed | JetBrains |
|---|---|---|---|---|---|---|
| 이미 쓰는 Claude·ChatGPT 구독으로 그 회사 에이전트 쓰기 | ✅ 공식 CLI 그대로 | △ Claude는 Copilot 구독이나 API 키, Codex는 ChatGPT 계정 가능 | ❓ 공식 페이지에 언급 없음 | ❓ 공식 페이지에 언급 없음 | △ 에이전트가 자기 로그인을 씀. Claude 구독 사용은 바뀌었다는 Zed 공지가 있음 | ✅ "기존 구독이나 API 키" 사용 가능 |
| 여러 회사 에이전트를 한 에디터에서 | ✅ Claude Code, Codex, Antigravity, Copilot, OpenCode, 로컬 모델 | ✅ Copilot, Claude, Codex | △ 여러 회사 모델은 고를 수 있지만 Cursor 에이전트 안에서 | △ 여러 회사 모델, Cascade 에이전트 안에서 | ✅ ACP로 Claude, Codex, OpenCode, Copilot, Cursor 등 | ✅ Junie, Claude Agent, Codex, Copilot, OpenCode, ACP 에이전트 |
| 같은 일을 여러 에이전트에게 맡겨 결과 비교 | ✅ 비교 모드 | ❓ | △ 여러 에이전트 병렬 실행은 있음, 비교 화면은 ❓ | ❓ | ❓ | ❓ |
| 다른 회사 에이전트의 교차 검토 | ✅ Claude·Codex에게 검토 맡기기 | ❓ | ❓ | ❓ | ❓ | ❓ |
| 편집기 안에서 블록별 수락·되돌리기 | ✅ | ✅‡ | ✅‡ | ✅‡ | ✅‡ | ✅‡ |
| 에이전트 차례마다 체크포인트 | ✅ 프로젝트 밖 별도 저장소 | ✅‡ | ✅‡ | ✅‡ | ❓ | ❓ |
| 작업마다 별도 작업 복사본(worktree) | ✅ 로컬 | △ 클라우드 세션(실험적) | ✅ 클라우드 에이전트(자기 서버에서) | △ Devin Cloud 에이전트(Pro 이상) | ❓ | ❓ |
| 에디터 안 브라우저를 에이전트가 조작 | ✅ 작업마다 프로필 분리 | ❓ | ❓ | ❓ | ❌ | ❓ |
| 위험한 브라우저 동작(결제·삭제·제출) 전에 묻기 | ✅ 관문 중계 | ❓ | ❓ | ❓ | 해당 없음 | ❓ |
| 브라우저 동작을 녹화해 AI 없이 재생 | ✅ 흐름 | ❌ | ❓ | ❓ | ❌ | ❓ |
| 사이트별 로그인 빌려주기 | ✅ | ❓ | ❓ | ❓ | 해당 없음 | ❓ |
| MCP 서버를 한 번 등록해 모든 에이전트에 | ✅ | △ VS Code 에이전트 기준 | △ Cursor 에이전트 기준 | △ | ✅ ACP 에이전트로 넘겨 줌 | ❓ |
| 스킬 설치 전 내용 검사 | ✅ | ❓ | ❓ | ❓ | ❓ | ❓ |
| 줄마다 누가 바꿨는지(git blame), 에이전트 커밋 표시 | ✅ 에이전트 커밋은 따로 표시 | △ 확장(GitLens)으로‡ | △ VS Code 기반, 확장으로‡ | △ VS Code 기반, 확장으로‡ | ✅ 사람 기준‡ | ✅ 사람 기준‡ |
| 한국어 우선 UI와 문서 | ✅ | △ 언어 팩‡ | ❓ | ❓ | ❓ | △ 언어 팩‡ |
| 텔레메트리 | ❌ 없음 | 있음, 끌 수 있음‡ | ❓ | ❓ | ❓ | ❓ |
| Windows | ✅ 우선 지원 | ✅‡ | ✅‡ | ✅‡ | ✅‡ | ✅‡ |
| macOS·Linux | ❌ 아직 | ✅‡ | ✅‡ | ✅‡ | ✅‡ | ✅‡ |
| 에디터 자체 가격 | 무료(GPL-3.0) | 에디터 무료‡, Copilot 요금제 ❓ | 무료~$200/월 | Devin 기준 무료~$200/월 | 무료, 유료 요금제 있음 ❓ | ❓ 크레딧 과금 |
| 소스 공개 | ✅ GPL-3.0 | 에디터는 MIT‡ | ❌‡ | ❌‡ | ✅‡ | 일부‡ |

## 제품별 설명

### VS Code + GitHub Copilot

- Copilot 자신의 에이전트 말고도 Claude와 Codex를 같은 창에서 쓸 수 있어요.
- Claude는 Copilot 구독으로 쓰거나 자기 API 키로 써요. Codex는 Copilot Pro+로 로그인하거나 ChatGPT 계정(무료 계정도 가능)으로 써요.
- 클라우드에서 돌리는 세션은 아직 실험적이라고 공식 문서에 나와 있어요. 로컬 세션은 그 창을 닫으면 멈춰요.
- **Pado와 다른 점:** VS Code는 확장 생태계가 가장 커요. Pado는 Open VSX 확장만 쓰고, Node 전용 확장은 일부만 돌아요. 반대로 Pado는 Antigravity·OpenCode·로컬 모델까지 같은 방식으로 붙이고, 비교 모드와 교차 검토, 브라우저 관문을 기본으로 갖고 있어요.

### Cursor

- 공식 사이트에 따르면 2026년 8월 SpaceX에 합류했어요. 요금제는 무료부터 월 $200까지 있고, 상위 요금제에 클라우드 에이전트가 포함돼요. 제3자 모델은 API 정가로 따로 과금된다고 적혀 있어요.
- 에이전트 창에서 작업 상태를 보고, 에이전트를 자기 서버의 별도 머신에서 오래 돌릴 수 있어요. Slack·GitHub 연동도 있어요.
- 이미 갖고 있는 Claude·ChatGPT 구독을 그대로 쓰는 방법은 공식 페이지에서 확인하지 못했어요(❓).
- **Pado와 다른 점:** Cursor는 자체 모델과 클라우드 실행이 강점이에요. Pado는 클라우드가 없고, 모든 실행이 내 PC 안에서 각 회사의 공식 CLI로 일어나요.

### Windsurf

- windsurf.com/pricing이 devin.ai/pricing으로 넘어가요. Devin(Cognition) 요금제는 무료, Pro 월 $20, Max 월 $200, Teams, Enterprise예요. 이 페이지에는 Windsurf 에디터와 자기 API 키(BYOK) 언급이 없어서, 지금 요금제와 에디터의 관계는 확인하지 못했어요(❓).
- Cascade가 에이전트 기능의 중심이에요(제3자 리뷰 기준, 공식 문서로 다시 확인하지 못함).
- **Pado와 다른 점:** Windsurf는 한 회사의 에이전트 안에서 여러 모델을 고르는 방식이에요. Pado는 여러 회사의 에이전트 자체를 나란히 써요.

### Zed

- Rust로 만든 빠른 네이티브 에디터예요. ACP로 Claude, Codex, OpenCode, Copilot, Cursor 같은 외부 에이전트를 붙여요.
- 외부 에이전트의 과금과 로그인은 각 회사가 해요. Zed는 외부 에이전트에 돈을 받지 않아요. Zed에 설정한 MCP 서버를 외부 에이전트에 넘길 수 있어요.
- Zed는 Anthropic의 과금 변경으로 ACP를 통한 Claude Code 사용이 Claude 구독 한도에서 빠진다고 공지했어요. 자세한 조건은 Zed와 Anthropic의 최신 공지를 확인해 주세요.
- **Pado와 다른 점:** Pado도 ACP를 쓰지만, Claude Code와 Codex는 공식 CLI를 직접 실행해요. Zed는 편집 성능과 협업 편집이 강점이고, Pado는 관문, 브라우저, 비교와 교차 검토가 강점이에요. Pado는 아직 Windows만 지원해요.

### JetBrains IDE

- Junie, Claude Agent, Codex, Copilot, OpenCode, ACP 에이전트를 쓸 수 있어요. 기존 구독이나 API 키, 또는 base URL을 가져와 쓸 수 있다고 공식 페이지에 나와 있어요.
- JetBrains AI는 크레딧으로 과금하고, 공개 API 요금으로 쓰는 방법도 있어요. 정확한 요금제 가격은 공식 페이지에서 확인하지 못했어요(❓).
- **Pado와 다른 점:** JetBrains는 언어별 정적 분석과 리팩터링이 가장 깊어요. Pado는 가볍고, 여러 에이전트를 안전하게 함께 부리는 쪽에 집중해요.

## Pado를 고르면 좋은 경우

- 이미 Claude, ChatGPT, Google, Copilot 구독이 있고, 에디터 구독을 하나 더 늘리고 싶지 않을 때
- 여러 회사의 에이전트를 같은 일에 붙여 결과를 비교하고, 서로 검토시키고 싶을 때
- 에이전트가 브라우저에서 결제·삭제·제출 같은 일을 하기 전에 꼭 묻게 하고 싶을 때
- 코드와 키가 내 PC와 AI 회사 밖으로 나가지 않기를 원할 때
- 한국어 UI와 문서가 편할 때

## 다른 에디터가 더 나은 경우

- macOS나 Linux를 쓸 때(Pado는 아직 Windows만)
- Microsoft 마켓에만 있는 확장이나 Node 전용 확장이 꼭 필요할 때 → VS Code
- 클라우드에서 에이전트를 오래 돌리고 싶을 때 → Cursor, VS Code(실험적), Devin
- 아주 큰 코드베이스의 깊은 정적 분석과 리팩터링 → JetBrains
- 가장 빠른 네이티브 편집과 실시간 협업 편집 → Zed

## 출처

- VS Code: [Third-party agents in Visual Studio Code](https://code.visualstudio.com/docs/copilot/agents/third-party-agents)
- Cursor: [cursor.com](https://cursor.com/), [cursor.com/pricing](https://cursor.com/pricing)
- Windsurf / Devin: [devin.ai/pricing](https://devin.ai/pricing) (windsurf.com/pricing에서 넘어감), [Windsurf 모델 문서](https://docs.windsurf.com/windsurf/models)
- Zed: [External Agents](https://zed.dev/docs/ai/external-agents), [What Anthropic's New Claude Billing Means for Zed Users](https://zed.dev/blog/anthropic-subscription-changes)
- JetBrains: [jetbrains.com/ai](https://www.jetbrains.com/ai/)
- Pado: 이 저장소의 코드와 [기능 안내](features.md)
