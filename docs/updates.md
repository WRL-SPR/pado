# Pado 자동 업데이트

Pado는 GitHub Releases에 올린 **서명된 매니페스트**로만 새 버전을 알아보고, 사용자가 두 번 동의해야 내려받고 설치한다. 자체 서버·텔레메트리는 없다.

- 판단(서명·해시·주소·버전·주기): `crates/pado-core/src/updater.rs`
- 네트워크·상태 줄·설치: `crates/pado-native/src/workspace/updater.rs`, `crates/pado-native/src/native_ui/settings.rs`(`update_pressed`)
- 매니페스트 생성·서명: `.github/workflows/release.yml`의 `Update manifest` 스텝

## 1. 동작

1. **확인.** 창이 뜨고 10초 뒤 별도 스레드에서 한 번 확인한다. 마지막 확인(`state.json`의 `update.lastCheck`)이 24시간 안이면 건너뛴다. 설정 → 일반 → 업데이트의 **지금 확인**은 언제든 바로 확인한다.
2. **받을 주소.**
   - `stable`: `https://github.com/WRL-SPR/pado/releases/latest/download/latest.json`과 `.minisig` (GitHub의 "최신 정식 릴리스" 주소. 초안·프리릴리스는 여기 걸리지 않는다)
   - `prerelease`: `https://api.github.com/repos/WRL-SPR/pado/releases?per_page=10`에서 `latest.json`을 가진 가장 최근 릴리스(초안 제외)를 골라 그 릴리스의 `latest.json`·`.minisig`
3. **검증.** (1) `latest.json`을 코드에 박힌 공개키(`PUBLIC_KEY`)로 minisign 서명 검증 → (2) 버전이 SemVer이고, `msi_url`이 이 저장소의 릴리스 파일 주소(`https://github.com/WRL-SPR/pado/releases/download/…`)이고, 리다이렉트를 포함해 HTTPS이며 호스트가 `github.com`·`objects.githubusercontent.com`·`release-assets.githubusercontent.com` 중 하나, `sha256`이 소문자 64자, `size`가 128MiB 이하 → (3) 지금 버전보다 새로울 때만(같거나 낮으면 무시: 옛 매니페스트 재전송으로 다운그레이드 불가). `stable` 채널에서는 `-rc` 같은 프리릴리스 버전을 무시한다.
4. **알림.** 상태 줄에 `새 버전 vX.Y.Z` 배지, 설정 화면에 같은 내용과 **받기** 단추. 자동으로 내려받지 않는다.
5. **동의 1 → 내려받기.** 배지를 누르면 버전·변경 요약·크기·SHA-256 앞 16자를 Windows 확인 창으로 보여 준다. 승인하면 `%TEMP%\pado-update\Pado-<ver>-x64.msi`로 받는다(`.part`로 받은 뒤 크기·SHA-256이 맞을 때만 이름을 바꾼다. 다르면 지우고 아무것도 바꾸지 않는다). 리다이렉트도 위 호스트 목록과 오프라인 관문을 통과해야만 따라간다.
6. **동의 2 → 설치.** 배지가 `vX.Y.Z 설치`로 바뀐다. 누르면 닫히게 될 것(저장 안 한 파일, 일하는 중인 에이전트 수, 열린 터미널)을 보여 주고 **저장하고 설치 / 취소**(저장할 파일이 없으면 **설치 / 취소**)를 묻는다. 승인하면 저장 안 한 파일을 저장하고(하나라도 실패하면 설치하지 않는다), 파일 해시를 한 번 더 확인한 뒤 `msiexec /i "<msi>" /passive /norestart /l*v "%TEMP%\pado-update\install.log"`를 띄우고 Pado를 끝낸다. 살아남는 터미널(데몬)은 그대로 남는다.
7. **실패.** 설치 중 오류는 Windows Installer가 이전 상태로 되돌린다. 설치 뒤 문제가 있으면 이전 버전 MSI를 실행하면 된다(`MajorUpgrade AllowDowngrades="yes"`).

## 2. 설정

| 키 (`settings.json`) | 기본값 | 뜻 |
|---|---|---|
| `pado.update.check` | `true` | 끄면 시작할 때 확인하지 않는다(수동 **지금 확인**은 가능) |
| `pado.update.channel` | `"stable"` | `"prerelease"`면 릴리스 후보(rc)도 알린다 |

**오프라인 모드**(`pado.network.offline`)가 켜져 있으면 자동·수동 모두 요청을 하나도 보내지 않는다(이 PC·허용 목록 주소라도). 모든 요청은 `pado_core::net::allow`를 먼저 거친다.

## 3. 데이터 폴더

Pado의 데이터 폴더는 `%LOCALAPPDATA%\dev.pado.app`이다(`docs/release-plan.md`의 `%LOCALAPPDATA%\Pado`는 계획 당시 표기, 코드 기준이 맞다). 업데이트는 이 폴더를 건드리지 않는다.

- 내려받기·설치 기록은 `%TEMP%\pado-update`에만 쓴다. 데이터 폴더에 쓰는 것은 `state.json`의 `update.lastCheck` 한 값뿐이다.
- MSI(`installer/pado.wxs`)는 `%LOCALAPPDATA%\Programs\Pado`, 시작 메뉴 바로가기, 자신이 만든 HKCU 키만 설치·제거한다. 업그레이드(`MajorUpgrade`)는 이전 제품을 제거하고 새로 설치하는데, 이때도 데이터 폴더는 MSI의 구성 요소가 아니라 남는다.

## 4. 서명 키 만들기와 등록 (관리자가 한 번)

키는 사람이 로컬에서 만든다. 저장소에는 **공개키만** 커밋한다.

1. minisign 설치: `https://github.com/jedisct1/minisign/releases` (Windows는 `minisign-<ver>-win64.zip`, `.minisig`로 진위 확인 가능). 또는 `scoop install minisign`.
2. 키 쌍 만들기(암호를 묻는다. 길고 무작위인 암호를 쓰고 비밀번호 관리자에 보관):
   ```powershell
   minisign -G -p pado-update.pub -s pado-update.key
   ```
3. **공개키 커밋:** `pado-update.pub`의 둘째 줄(`RW`로 시작)을 `crates/pado-core/src/updater.rs`의 `PUBLIC_KEY`에 넣는다.
   ```rust
   pub const PUBLIC_KEY: &str = "RWQ...";
   ```
   이 값이 비어 있는 빌드는 업데이트를 확인하지 않는다(설정 화면에 "서명 키 없음"으로 보인다).
4. **GitHub Secrets 등록** (저장소 Settings → Secrets and variables → Actions):
   - `PADO_UPDATE_MINISIGN_KEY`: `pado-update.key` 파일 **전체 내용**(두 줄, `untrusted comment:` 줄 포함)
   - `PADO_UPDATE_MINISIGN_PASS`: 2단계의 암호
5. 개인키 파일은 오프라인 저장 매체 등 안전한 곳에 백업하고 작업 폴더에서 지운다.

시크릿이 없으면 `release.yml`은 매니페스트 스텝을 건너뛰고 MSI만 올린다(그 릴리스는 자동 업데이트로 알려지지 않는다). 시크릿이 있는데 `PUBLIC_KEY`가 비었거나 다른 키면, 스텝이 서명을 코드의 공개키로 다시 검증하다 실패해 릴리스가 멈춘다.

## 5. 릴리스할 때

1. `Cargo.toml`의 `[workspace.package] version`을 올리고(필요하면 `CHANGELOG.md`에 `## [x.y.z]` 절을 쓴다. 그 내용이 매니페스트의 변경 요약이 된다) 태그 `vX.Y.Z`를 푸시한다.
2. `release.yml`이 MSI(서명 시크릿이 있으면 SignPath 서명)를 만든 뒤 `latest.json`과 `latest.json.minisig`를 만들어 초안 릴리스에 함께 올린다. 매니페스트의 `sha256`은 서명까지 끝난 최종 MSI의 값이다.
3. 초안을 사람이 게시한다. 게시된 정식 릴리스가 되어야 `releases/latest/download/latest.json`이 그 릴리스를 가리킨다.

확인(선택):

```powershell
minisign -V -P <PUBLIC_KEY> -m latest.json
(Get-FileHash Pado-X.Y.Z-x64.msi -Algorithm SHA256).Hash.ToLower()   # latest.json의 sha256과 같아야 함
```

## 6. 키를 바꾸거나 잃었을 때

- 공개키는 실행 파일에 박혀 있으므로, 키를 바꾸려면 **새 공개키를 넣은 버전을 옛 키로 서명해** 한 번 내보낸 뒤 시크릿을 새 키로 바꾼다.
- 개인키를 잃었거나 유출됐다면 옛 키로는 더 이상 믿을 수 없다. 새 키를 넣은 버전을 내고, 사용자에게 GitHub Releases에서 MSI를 직접 받아 설치하라고 알린다(README·릴리스 노트). 유출된 키로 서명된 매니페스트라도 `msi_url`은 이 저장소의 릴리스 파일만, 버전은 지금보다 높을 때만 받는다.

## 7. 검증 방법 (개발)

- `cargo +stable-x86_64-pc-windows-msvc test --release --manifest-path crates/pado-core/Cargo.toml updater` — 서명·버전 비교·주기·호스트 목록·해시·`msiexec` 명령, minisign 도구가 만든 실제 서명 벡터.
- `npm run test:native` 중 `workspace::updater` — 이 PC에 띄운 가짜 릴리스 서버로 새 버전 감지, 서명 불일치 거부, 해시 불일치 거부(파일이 남지 않음), 다른 호스트의 MSI 거부, 오프라인이면 요청 0건, 정상이면 내려받기까지.
