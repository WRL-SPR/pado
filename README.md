# Pado (파도)

**내 구독 그대로, 내 PC 안에서. 여러 AI를 안전하게 함께 부리는 한국어 코드 에디터예요.**

이미 쓰고 있는 구독(Claude, ChatGPT, Google, GitHub Copilot)을 각 회사의 공식 CLI로 그대로 써요. 편집기는 VS Code 수준의 언어 기능을 갖췄어요. 텔레메트리도, Pado 서버도 없어요. 코드와 키는 내 PC와 AI 회사 사이만 오가요.

### 에이전트와 작업

- Claude Code, Codex, Antigravity, GitHub Copilot(OpenCode), OpenCode, Ollama·LM Studio 로컬 모델을 한 곳에서 써요.
- 말로 일을 맡겨요. 새 작업, 끝까지 맡기기(따로 쓰는 복사본에서), 여러 에이전트에게 같은 일을 맡겨 비교하기.
- 바뀐 코드는 편집기 안에서 블록마다 수락하거나 되돌려요. 체크포인트로 언제든 돌아가요.

### 안전

- **검증 관문:** 에이전트의 코드 변경, 스킬·MCP·확장 설치, 위험한 브라우저 동작을 한 파이프라인으로 검사해요. 안전하면 그대로 두고, 아니면 물어요.
- 다른 회사 에이전트끼리 서로의 변경을 교차 검토해요.

### Pado 브라우저

- 작업마다 따로 쓰는 브라우저가 Pado 안에 있어요. 에이전트가 개발 서버를 열어 누르고 입력하고, 사용자는 옆에서 지켜봐요.
- 저장한 흐름은 AI 없이 다시 실행해요. "보지 않고 실행"을 고르면 이미지·글꼴·미디어를 받지 않는 가벼운 브라우저로 돌려요.
- 로그인은 Pado 개인 브라우저에서 하고, 필요한 사이트 하나만 작업에 빌려줘요. 빌려준 사이트에서는 제출·결제·삭제를 매번 물어요.

### 편집기

- VS Code 설정 체계와 Open VSX 확장, Pado Ink·Pado Paper 테마
- 커서가 있는 줄을 마지막으로 바꾼 사람과 커밋을 줄 끝에 보여 줘요(git blame). 에이전트가 함께 쓴 커밋은 따로 표시해요.
- 코드 지도와 영향 범위, 모든 에이전트가 함께 쓰는 기억 저장소, MCP 서버와 스킬 관리

앞으로의 계획은 [ROADMAP.md](ROADMAP.md)에 있어요.

## 개발

필요한 것: Node.js 20 이상, Rust(MSVC), Windows의 WebView2, git.

```bash
npm install
npm run tauri dev
```

Windows에서는 경로 길이 제한 때문에 `src-tauri/.cargo/config.toml`로 cargo 빌드 폴더를 짧은 경로로 옮겨 쓰면 편해요(저장소에는 넣지 않아요). 예:

```toml
[build]
target-dir = "C:/pado-target"
```

## 라이선스

| 무엇 | 라이선스 |
|---|---|
| 앱 본체 (`src/`, `src-tauri/`, `scripts/` 등, 아래 예외 제외) | [GPL-3.0-or-later](LICENSE) |
| 기본 테마 `src/themes/` (Pado Ink, Pado Paper) | [MIT](src/themes/LICENSE) |
| 확장 SDK, 확장 예제 (앞으로 추가) | MIT (각 폴더의 LICENSE) |
| 이름 "Pado"와 로고 `brand/` | 모든 권리 보유. 라이선스 대상이 아니에요. [brand/README.md](brand/README.md) 참고 |

코드를 고쳐서 배포하는 건 GPL-3.0에 따라 자유롭지만, 고친 버전을 "Pado"라는 이름이나 Pado 로고로 내놓을 수는 없어요.
사용한 오픈소스 목록은 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에 있어요. 기여 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)를 보세요.
