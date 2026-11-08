# Pado (파도)

한국어로 먼저 만든, 가벼운 AI 코드 에디터예요. 이미 쓰고 있는 구독(Claude, ChatGPT, Google, GitHub Copilot)을 각 회사의 공식 CLI로 그대로 쓰고, 편집기는 VS Code 수준의 언어 기능을 갖췄어요.

- 말로 일을 맡기고(새 작업, 맡기기, 비교), 바뀐 코드는 블록마다 수락하거나 되돌려요.
- Claude Code, Codex, Antigravity, GitHub Copilot(OpenCode), OpenCode, Ollama·LM Studio 로컬 모델
- 코드 지도와 영향 범위, MCP 서버와 스킬을 모든 에이전트에 함께 연결
- VS Code 설정 체계와 Open VSX 확장, Pado Ink·Pado Paper 테마

## 개발

필요한 것: Node.js 20 이상, Rust(MSVC), Windows의 WebView2.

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
