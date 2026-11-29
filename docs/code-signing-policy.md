# Code signing policy

> 한국어 요약은 [아래](#한국어-요약)에 있어요.

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

**Status (2026-11-20):** not signed yet. `1.0.0-rc.1` is to be published unsigned first so that the project can apply to SignPath Foundation, which asks for a release already published in the format to be signed. Until a signing certificate is granted, Windows SmartScreen may warn when the installer runs; check the file against the release's `SHA256SUMS.txt`. This page describes the policy that applies once signing is in place.

## What is signed

Only files built from this repository's source by its release workflow:

| File | What it is |
|---|---|
| `pado.exe` | The Pado application (`crates/pado-native`), signed before it goes into the installer |
| `Pado-<version>-x64.msi` | The per-user Windows installer built with WiX v5 from `installer/pado.wxs` |

Nothing else is signed: no third-party program, no file built on a developer's computer, and no build of a fork. Pado does not bundle or sign the agent CLIs, language servers, MCP servers or models it can work with; those come from their own publishers.

## Where the build comes from

- Every signed file is built by [`.github/workflows/release.yml`](../.github/workflows/release.yml) on a GitHub-hosted `windows-latest` runner, from a version tag (`vX.Y.Z` or `vX.Y.Z-rc.N`) pushed to [github.com/WRL-SPR/pado](https://github.com/WRL-SPR/pado).
- The workflow checks that the tag matches the version in `Cargo.toml`, runs the whole test suite, builds `pado.exe`, submits it to SignPath, builds the MSI around the signed `pado.exe`, and submits the MSI. SignPath verifies the GitHub run (repository, workflow, tag) that produced each artifact before signing it.
- Signing requests are only made when the SignPath secrets are set; without them the release workflow builds an unsigned MSI. Local builds are never signed.
- Each release publishes `SHA256SUMS.txt`. Update manifests are signed separately with minisign, with a key whose public half is in the source ([docs/updates.md](updates.md)).

## Team roles

| Role | Who | What they do |
|---|---|---|
| Committers and reviewers | The owner of the [WRL-SPR](https://github.com/WRL-SPR) GitHub account and collaborators with write access to `WRL-SPR/pado` | Write and review changes. Outside contributions arrive as pull requests and are reviewed by a committer before they are merged. Every commit carries a DCO sign-off ([CONTRIBUTING.md](../CONTRIBUTING.md)). |
| Approvers | The maintainer of `WRL-SPR/pado` (WRL-SPR) | Push release tags and approve each signing request in SignPath. |

All members with write access use multi-factor authentication on GitHub. Changes reach `main` only through review, and a release tag is pushed only by an approver.

## Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, with one exception that can be turned off:

- **Update check:** once a day Pado downloads a signed update manifest from GitHub Releases (`github.com`). No identifier or usage data is sent. Turn it off with **Settings → General → Updates → Check for updates** (`pado.update.check`) or offline mode.

Everything else happens only after the user sets it up: AI providers and agents the user connects receive the requests and code context the user sends them; the MCP registry, GitHub skills, Open VSX and language-server downloads are contacted only when the user searches or installs. **Offline mode** (`pado.network.offline`) blocks every connection Pado itself opens except this computer and the addresses the user allows. Pado has no telemetry and no server of its own. Crash reports stay on this computer.

## Reporting

Report a signed file that did not come from this process, or any security issue, privately as described in [SECURITY.md](../SECURITY.md).

---

## 한국어 요약

무료 코드 서명은 [SignPath.io](https://about.signpath.io/)가 제공하고, 인증서는 [SignPath Foundation](https://signpath.org/)이 발급해요. **2026-11-20 현재 아직 서명하지 않았어요.** SignPath Foundation은 서명할 형식으로 이미 공개된 릴리스를 요구해서, `1.0.0-rc.1`을 서명 없이 먼저 공개해요.

- **서명하는 것:** 이 저장소의 소스로 릴리스 워크플로가 만든 `pado.exe`와 `Pado-<버전>-x64.msi`뿐이에요. 다른 사람의 프로그램, 개발자 PC에서 만든 파일, 포크의 빌드는 서명하지 않아요.
- **빌드 출처:** `WRL-SPR/pado`에 푸시한 버전 태그에서 GitHub의 `windows-latest` 러너가 `.github/workflows/release.yml`로 빌드해요. 태그와 `Cargo.toml`의 버전이 같은지 확인하고, 전체 테스트를 돌린 뒤 `pado.exe`를 서명하고, 서명한 `pado.exe`로 MSI를 만들어 다시 서명해요. 로컬 빌드는 서명하지 않아요.
- **역할:** 커미터·리뷰어는 `WRL-SPR` 계정의 주인과 `WRL-SPR/pado`에 쓰기 권한이 있는 협업자예요. 바깥 기여는 풀 리퀘스트로 받아 커미터가 검토한 뒤 합쳐요. 승인자는 저장소 관리자(`WRL-SPR`)로, 릴리스 태그를 푸시하고 SignPath의 서명 요청을 하나하나 승인해요. 쓰기 권한이 있는 사람은 모두 GitHub 2단계 인증을 써요.
- **개인정보:** 사용자가 요청하지 않으면 어떤 정보도 다른 시스템에 보내지 않아요. 예외는 하루 한 번의 업데이트 확인(GitHub Releases에서 서명된 매니페스트를 받음, 식별자나 사용 기록은 보내지 않음)이고, 설정이나 오프라인 모드로 끌 수 있어요. 텔레메트리와 자체 서버는 없어요.
