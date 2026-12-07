# Server Check

macOS 메뉴바 / Windows 트레이에 상주하면서 서버 상태를 주기적으로 확인하는 Tauri 2 데스크톱 앱입니다.

- **HTTP** health check: 상태 코드, 응답 본문 문자열, 메서드/헤더/바디, 자체 서명 인증서 허용
- **TCP** health check: 포트 연결 가능 여부
- **GitLab pipeline** health check: 프로젝트(+브랜치)의 최신 파이프라인 상태
- 모든 설정은 `~/.server-check.json` 하나에 저장되고, 파일이 바뀌면 자동으로 다시 읽습니다

## 화면

- **메뉴바/트레이 아이콘**: 전체 상태 색상(🟢 정상 · 🟡 경고 · 🔴 장애 · ⚪ 미확인), macOS에서는 아이콘 옆에 `3/4` 같은 정상 개수 표시
- **트레이 메뉴**: 각 체크의 상태와 메시지. 항목을 클릭하면 해당 URL이나 GitLab 파이프라인 페이지가 열립니다.
  `Check Now`, `Open Dashboard…`, `GitLab Activity…`, `Edit ~/.server-check.json…`, `Reload Config`, `Launch at Startup`, `Quit`
- **대시보드 창**: 상태 표(`Status`), GitLab 프로젝트 활동 피드(`Activity`, 새 항목 알림 및 브라우저 바로가기), 설정 JSON 편집기(`Config`, 저장 전 검증, ⌘S 저장)
- 상태가 바뀌면(정상 → 장애, 장애 → 복구 등) 시스템 알림

창을 닫아도 앱은 트레이에 남아 있고, macOS에서는 Dock 아이콘 없이 메뉴바에만 표시됩니다.

## 빌드 / 실행

필요: Rust (stable), macOS의 경우 Xcode Command Line Tools.

```sh
cd src-tauri
cargo run                  # 개발 실행
cargo test                 # 설정 파싱 테스트
```

`.app` / `.dmg` 번들을 만들려면 Tauri CLI를 사용합니다.

```sh
cargo install tauri-cli --version "^2" --locked
cd src-tauri && cargo tauri build
# → src-tauri/target/release/bundle/macos/Server Check.app
```

프론트엔드는 빌드 단계가 없는 정적 파일(`ui/`)이라 Node가 필요 없습니다.

## GitHub Actions 자동 빌드

[.github/workflows/build.yml](.github/workflows/build.yml)

- `main`/`master` push, PR, 수동 실행: macOS(universal) · Windows에서 테스트 후 빌드.
  결과물은 실행 페이지의 **Artifacts**(`server-check-macOS` / `-Windows`)에서 받습니다.
- `v*` 태그 push: 빌드 후 GitHub Release를 만들고 설치 파일을 첨부합니다.

```sh
git tag v0.1.0 && git push origin v0.1.0
```

| OS | 결과물 |
| --- | --- |
| macOS | `Server Check_<ver>_universal.dmg` (Intel + Apple Silicon) |
| Windows | `.msi`, `_x64-setup.exe` (NSIS) |

코드 서명을 하지 않은 빌드라 처음 실행할 때 경고가 뜹니다.
- macOS: 실행 시 차단되면 **시스템 설정 → 개인정보 보호 및 보안 → 그래도 열기**, 또는 `xattr -dr com.apple.quarantine "/Applications/Server Check.app"`
- Windows: SmartScreen 창에서 **추가 정보 → 실행**

## 설정: `~/.server-check.json`

첫 실행 시 예제 설정이 자동으로 생성됩니다(권한 `0600`). 전체 예시는 [server-check.example.json](server-check.example.json)을 참고하세요.
테스트용으로 다른 경로를 쓰려면 `SERVER_CHECK_CONFIG=/path/to/config.json`을 지정합니다.

### 전역 옵션

| 키 | 기본값 | 설명 |
| --- | --- | --- |
| `interval_secs` | `60` | 기본 검사 주기(최소 5초) |
| `timeout_secs` | `10` | 기본 타임아웃 |
| `notify` | `true` | 상태 변경 시 시스템 알림 |
| `show_title` | `true` | macOS 메뉴바 아이콘 옆에 `정상/전체` 표시 |
| `gitlab.url` | `https://gitlab.com` | GitLab 체크의 기본 서버 |
| `gitlab.token` / `gitlab.token_env` | – | 기본 Personal/Project Access Token(`read_api`), 또는 토큰을 담은 환경변수 이름 |
| `gitlab.activity` | (자동) | GitLab 프로젝트 활동 Atom 피드(`/dashboard/projects.atom`) 설정 (`enabled`, `interval_secs`, `notify`, `url`, `insecure`). 생략 시 `gitlab.url`과 `gitlab.token`이 모두 있으면 자동 활성화 |
| `checks` | `[]` | 체크 목록 |

### 모든 체크 공통

| 키 | 설명 |
| --- | --- |
| `name` | 표시 이름(고유해야 함) |
| `type` | `http` · `tcp` · `gitlab_pipeline` |
| `enabled` | `false`면 일시 중지(기본 `true`) |
| `interval_secs`, `timeout_secs` | 전역 값 덮어쓰기 |

### `http`

| 키 | 기본값 | 설명 |
| --- | --- | --- |
| `url` | (필수) | `http://` 또는 `https://` |
| `method` | `GET` | |
| `headers` | `{}` | |
| `body` | – | 요청 본문 문자열 |
| `expected_status` | `[]` | 허용 상태 코드. 비어 있으면 2xx/3xx 모두 정상 |
| `contains` | – | 응답 본문에 반드시 포함되어야 하는 문자열 |
| `insecure` | `false` | TLS 인증서 검증 생략 |
| `follow_redirects` | `true` | |

### `tcp`

| 키 | 설명 |
| --- | --- |
| `host` | 호스트명 또는 IP |
| `port` | 포트 |

### `gitlab_pipeline`

| 키 | 설명 |
| --- | --- |
| `project` | `group/project` 경로 또는 숫자 프로젝트 ID |
| `ref` | 브랜치/태그. 생략하면 모든 ref 중 최신 파이프라인 |
| `finished_only` | `true`면 실행 중인 파이프라인은 건너뛰고 마지막으로 끝난 결과를 표시 |
| `url`, `token`, `token_env`, `insecure` | `gitlab.*` 기본값 덮어쓰기 |

파이프라인 상태 매핑: `success` → 🟢, `failed` → 🔴, `canceled`/`skipped` → 🟡, `running`/`pending` 등 → 🔵(진행 중, 알림 없음).

> macOS에서 Finder/Dock으로 실행한 앱은 셸의 환경변수를 상속하지 않으므로, `token_env`보다 `token`을 직접 적는 편이 확실합니다.

## 구조

```
ui/                    대시보드 (정적 HTML/CSS/JS, window.__TAURI__ 사용)
src-tauri/src/
  main.rs              앱 진입점, 창 닫기 → 숨김, Dock 숨김
  config.rs            ~/.server-check.json 스키마, 로드/검증/저장
  checks.rs            HTTP / TCP / GitLab 체크 구현
  monitor.rs           스케줄러(1초 tick), 설정 파일 변경 감지, 상태 → 이벤트/알림
  tray.rs              트레이 아이콘/메뉴/메뉴바 타이틀
  commands.rs          대시보드에서 호출하는 Tauri 커맨드
```
