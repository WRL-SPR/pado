<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/pado-mark-dark.svg">
    <img src="brand/pado-mark-light.svg" width="100" alt="Pado 로고">
  </picture>
</p>

<h1 align="center">Pado · 파도</h1>

<p align="center"><strong>여러 AI 에이전트와 함께 만드는 네이티브 코드 에디터</strong><br>Ride the flow · 흐름을 타는 코딩</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-526b77" alt="GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/platform-Windows-0078D6" alt="Windows">
  <img src="https://img.shields.io/badge/status-개발%20중-e68a5b" alt="개발 중">
  <img src="https://img.shields.io/badge/UI-Rust%20%2B%20GPUI-875f50" alt="Rust와 GPUI">
</p>

<p align="center">
  <a href="#시작하기">시작하기</a> · <a href="#주요-기능">주요 기능</a> · <a href="#개발-현황">개발 현황</a> · <a href="ROADMAP.md">로드맵</a> · <a href="CONTRIBUTING.md">기여하기</a>
</p>

<p align="center"><img src="docs/images/pado-main.png" width="900" alt="Pado의 기존 작업 화면과 코드 변경 검토 화면"></p>
<p align="center"><sub>기존 Tauri 화면의 스크린샷입니다. 현재 기본 개발 화면은 GPUI 네이티브 화면입니다.</sub></p>

---

Pado는 코드 편집과 AI 작업을 한곳에서 이어 주는 무료 오픈소스 에디터입니다. 프로젝트를 열고, 원하는 에이전트에 작업을 맡기고, 변경과 검증 결과를 확인할 수 있습니다. 기존 AI 도구의 계정과 CLI를 활용하며, 지원 범위와 사용 요금은 각 제공자의 조건에 따릅니다.

**로컬 우선 · 여러 에이전트 · 개발자가 통제하는 검토**

현재 Windows와 한국어를 우선해 개발하고 있습니다. 다국어 지원을 지향하며, 다른 운영체제 지원은 향후 과제입니다. Pado 자체 서버와 텔레메트리는 없지만, 외부 AI 제공자를 사용하면 요청과 필요한 문맥이 해당 제공자에 전달됩니다.

## 작업 흐름

![프로젝트 열기, 작업 맡기기, 결과 검토로 이어지는 Pado 작업 흐름](docs/images/pado-workflow.svg)

<sub>작업 흐름을 설명하는 개념도입니다. 실제 화면과 기능별 지원 범위는 [네이티브 검증표](docs/native-editor.md)를 확인하세요.</sub>

## 주요 기능

### 여러 에이전트와 작업하기

Claude Code, Codex, OpenCode와 ACP 에이전트 등과 연결해 작업합니다. 작업을 별도의 Git worktree에 맡기거나 여러 에이전트의 결과를 비교할 수 있습니다. 세션 보드와 작업판은 진행 상황과 작업 기록을 살펴보는 공간을 제공합니다.

### 변경을 살펴보고 검증하기

에이전트가 바꾼 코드와 테스트 결과, 위험 신호를 확인하고 필요한 변경을 수락하거나 되돌릴 수 있습니다. 교차 검토와 체크포인트도 지원합니다. 네이티브 화면의 구역별 검토는 이식 중이며 파일 유형에 따른 지원 범위가 다릅니다.

### 편집과 개발을 한곳에서

네이티브 화면에서 파일 탐색과 편집, 검색, 언어 서버, 터미널을 사용합니다. 인라인 지시 편집과 제안 제공자도 개발 중입니다. 기존 Tauri 화면은 Monaco와 확장 연동을 사용하며, 네이티브 화면의 지원 범위는 다릅니다.

### 브라우저와 재사용 가능한 도구

작업별 브라우저와 Playwright MCP로 웹 작업을 돕고, 브라우저 동작을 흐름으로 기록해 재생할 수 있습니다. MCP 서버, 스킬, 역할과 로컬 기억을 관리해 작업에 활용합니다. 브라우저 배치와 일부 기능은 화면별로 다릅니다.

자세한 기능 설명은 [기능 안내](docs/features.md), 네이티브 이식과 검증 범위는 [네이티브 검증표](docs/native-editor.md)를 확인하세요. 기능 안내에는 기존 화면의 기능도 포함됩니다.

## 시작하기

> **개발 중인 소프트웨어입니다.** 공개 설치 파일은 아직 없으며 현재 소스에서 실행합니다. Windows 10/11, Node.js 20 이상, Rust와 MSVC 빌드 도구, Git, WebView2가 필요합니다.

```bash
git clone https://github.com/WRL-SPR/pado.git
cd pado
npm install
npm run dev
```

| 명령 | 용도 |
|---|---|
| `npm run dev` | GPUI 네이티브 개발 화면 실행 |
| `npm run test:native` | 네이티브 검사 |
| `npm run build` | 네이티브 빌드 |
| `npm run dev:legacy` | 기존 Tauri 화면 실행 |

에이전트 연결에는 해당 도구의 설치와 인증이 필요할 수 있습니다. 제공자와 모델에 따라 별도의 구독 또는 API 요금이 발생합니다. 로컬 모델 연결도 지원 범위에 따라 사용할 수 있습니다.

## 개발 현황

Pado는 Tauri·React 기반 화면에서 Rust·GPUI 네이티브 화면으로 전환하고 있습니다. 기존 화면의 모든 기능이 네이티브에서 동일하게 검증된 것은 아닙니다. 실제 Windows 창에서의 입력·권한·변경 검토와 기존 데이터 호환성을 확인한 뒤 구형 화면을 제거할 계획입니다.

앞으로는 세션 복구와 병렬 작업 관리, 제공자 연결을 개선하고, 프로젝트와 에이전트의 능력·사용 한도에 맞춰 역할을 추천하는 **초소형 로컬 AI 조율 계층**을 연구합니다. 이 모델은 개발 중인 계획이며 탭 자동완성과 별개입니다. 진행 순서와 완료 기준은 [로드맵](ROADMAP.md)에 있습니다.

## 문서

| 문서 | 내용 |
|---|---|
| [기능 안내](docs/features.md) | 작업, 에이전트, 브라우저와 도구 사용법 |
| [네이티브 검증표](docs/native-editor.md) | 화면 이식 현황과 검증되지 않은 항목 |
| [로드맵](ROADMAP.md) | 개발 방향과 우선순위 |
| [프로젝트 비교](docs/comparison.md) | 다른 개발 도구와의 비교 및 출처 |
| [기여 안내](CONTRIBUTING.md) | 개발 규칙과 기여 방법 |

## 기여하기

버그 제보, 사용 경험, 문서와 코드 기여를 환영합니다. 작업을 시작하기 전에 [기여 안내](CONTRIBUTING.md)를 읽어 주세요. 커밋에는 DCO 서명(`git commit -s`)이 필요합니다.

## 라이선스

앱 본체는 [GPL-3.0-or-later](LICENSE)로 배포합니다. 기본 테마는 [MIT](src/themes/LICENSE), Pado 이름과 로고는 별도의 [브랜드 정책](brand/README.md)을 따릅니다. 사용한 오픈소스는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에서 확인할 수 있습니다.
