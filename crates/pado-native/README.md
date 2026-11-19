# Pado 네이티브 편집기

제품 목표·구현 상태·한도·AI 제공자 설정·미완료 항목은 [네이티브 편집기 검증표](../../docs/native-editor.md)에 있습니다. 개발 기본 실행은 저장소 루트에서 `npm run dev -- C:/path/to/project`입니다. 기존 Tauri 화면은 `npm run dev:legacy`로 실행합니다. 설치 앱 교체와 전체 기능 이식은 아직 완료되지 않았습니다.

Windows PowerShell, 저장소 루트에서:

```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'pado-native-target'
cargo +stable-x86_64-pc-windows-msvc run --release -p pado-native -- C:/path/to/project
cargo +stable-x86_64-pc-windows-msvc test --release -p pado-native
```

`crates/` 아래 크레이트는 루트 workspace 하나로 빌드되며 lock은 루트 `Cargo.lock` 하나입니다. `CARGO_TARGET_DIR`을 지정하지 않으면 산출물은 루트 `target`에 쌓입니다(git이 무시). 긴 Windows 경로의 링크 오류를 피하기 위해 짧은 target 경로를 사용합니다. 이 경로는 개인 컴퓨터 설정이므로 저장소의 cargo 설정에 고정하지 않습니다. 빌드 산출물이나 모델을 커밋하지 않습니다.

AI는 기본으로 꺼져 있습니다. `PADO_FIM_URL`을 지정하면 로컬 llama.cpp 호환 자동완성을, `PADO_EDIT_URL`·`PADO_EDIT_MODEL`을 지정하면 지시문 편집을 사용합니다. 코드는 지정한 제공자에 보내지므로 로컬 처리만 원하면 로컬 주소만 설정하세요. 모델·서버를 자동으로 설치하거나 시작하지 않습니다.

GPL-3.0-or-later. GPUI의 Apache-2.0 예제/API를 바탕으로 자체 작성한 셸이며 Zed의 GPL 편집기 구현을 사용하지 않습니다.
