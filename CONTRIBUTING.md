# Pado에 기여하기

고마워요! 이슈와 풀 리퀘스트 모두 환영해요.

## 서명 (DCO)

모든 커밋에는 [Developer Certificate of Origin](https://developercertificate.org/)에 동의한다는 서명이 있어야 해요. 내가 쓴 코드이거나 이 라이선스로 낼 권리가 있다는 뜻이에요.

```bash
git commit -s -m "고친 내용"
```

`-s`를 붙이면 커밋 메시지 끝에 `Signed-off-by: 이름 <이메일>`이 들어가요.

## 라이선스

- 앱 본체에 낸 기여는 GPL-3.0-or-later로 배포돼요.
- `src/themes/`처럼 MIT 표시가 있는 폴더에 낸 기여는 MIT로 배포돼요.
- `brand/`(이름과 로고)는 기여를 받지 않아요.

나중에 외부 기여를 받기 시작할 때, 이중 라이선스가 필요해지면 CLA(기여자 라이선스 동의)를 추가로 받을 수 있어요. 그 전에 미리 알릴게요.

## 개발 규칙

- 화면 글은 한국어로, 쉬운 말로 써요.
- 새 의존성은 GPL-3.0과 함께 쓸 수 있는 라이선스(MIT, Apache-2.0, BSD 등)만 써요. 바꾼 뒤 `node scripts/third-party-notices.mjs`로 목록을 다시 만들어요.
- 커밋 전에 `npx tsc --noEmit -p .`가 통과해야 해요. 규칙만 담은 파일의 시험은 `node --test src/agents/boardLogic.test.ts src/agents/scoring.test.ts`처럼 Node로 돌려요. 같은 규칙의 Rust 쪽은 `crates/pado-board`에서 `cargo test`로 돌려요.
