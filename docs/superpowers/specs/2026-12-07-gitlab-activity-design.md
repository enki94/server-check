# GitLab Activity 피드 및 새 항목 알림 설계

## 배경 및 목적
`server-check` 사용자가 GitLab 프로젝트 활동 피드(`/dashboard/projects.atom`)의 최신 항목을 트레이에서 바로 열어 확인하고, 새 활동(푸시, 커밋, 머지 등)이 올라오면 OS 알림을 즉시 받을 수 있게 한다.

## 목표 / 비목표
- **목표**
  - 기존 `~/.server-check.json`의 `gitlab.url` + `gitlab.token` (`PRIVATE-TOKEN` 헤더)을 재사용해 `{url}/dashboard/projects.atom`을 주기적으로 폴링한다.
  - 대시보드 창에 `Activity` 탭을 추가해 활동 목록(작성자, 제목, 커밋/요약 메시지, 시간, 클릭 시 브라우저 열기, 수동 새로고침)을 표시한다.
  - 트레이 메뉴에 `GitLab Activity…` 항목을 추가해 클릭 시 대시보드 창을 열면서 바로 `Activity` 탭으로 전환한다.
  - 최초 로드 이후 새로운 `<entry>` (`<id>` 기준)가 감지되면 기존 `tauri-plugin-notification`으로 OS 알림을 보낸다.
- **비목표**
  - 피드 항목 영구 DB 저장(메모리 내 최신 피드 목록 유지)
  - 별도 전용 창 분리, GitLab 댓글 작성/상호작용 기능

## 제약 사항
- 프론트엔드는 빌드 단계 없는 정적 파일(`ui/index.html`, `ui/main.js`, `ui/style.css`) 유지.
- 민감 토큰은 코드에 하드코딩하지 않고 `~/.server-check.json`에서만 읽는다.
- 기존 `checks` 동작 및 설정 파일 하위 호환성을 깨지 않는다.

## 검토한 접근 방식
1. **대시보드 내 `Activity` 탭 + 트레이 바로가기 (채택)**
   - 트레이에서 `GitLab Activity…` 클릭 시 `main` 창을 띄우고 `open-tab` 이벤트로 `Activity` 탭을 활성화.
   - 단일 창 구조를 유지해 상태 관리가 단순하고, `Status` / `Activity` / `Config` 전환이 빠르다.
2. **별도 전용 창 분리 (미채택)**
   - 서버 상태와 피드를 나란히 볼 수 있으나, 창/HTML/Tauri 설정이 늘어나 관리가 복잡해져 1번을 선택했다.

## 결정된 동작 및 구조
- **설정 (`~/.server-check.json`)**
  - 기존 `gitlab` 블록에 선택적 `activity` 설정 추가 (생략 시 `gitlab.url`과 `gitlab.token`이 있으면 자동 활성화):
    ```json
    "gitlab": {
      "url": "http://121.140.193.37:5000",
      "token": "glpat-...",
      "activity": {
        "enabled": true,
        "interval_secs": 60,
        "notify": true,
        "url": null,
        "insecure": false
      }
    }
    ```
  - 기본 URL은 `{gitlab.url}/dashboard/projects.atom`이며, `gitlab.activity.url`을 지정하면 해당 Atom 피드 URL을 직접 사용한다.
- **Atom 파싱 & 폴링 (`src-tauri/src/activity.rs`)**
  - 경량 XML 파서(`quick-xml` 또는 `roxmltree`)로 `<entry>`의 `id`, `title`, `updated`, `link[href]`, `author/name`, `author/username`, `summary`(HTML 태그 제거해 커밋 메시지/요약 추출)를 파싱한다.
  - 첫 폴링 성공 시 기존 `id` 집합만 기록하고 알림은 보내지 않는다. 이후 폴링에서 기존에 없던 `id`가 나타나면 알림을 발송한다(한 번에 여러 건이 들어오면 최신 항목 제목 + 외 N건 형태로 묶어 알림 스팸 방지).
  - 설정 변경(`reload`) 시 `url`이 바뀌면 기준 `id` 집합을 초기화한다.
- **UI & 트레이**
  - 트레이 메뉴: `Open Dashboard…` 바로 아래 `GitLab Activity…` 추가(읽지 않은 새 항목이 있으면 `GitLab Activity (N)…` 형태로 표시).
  - 대시보드 `Activity` 탭: 최신순 리스트, 새 항목 하이라이트, 클릭 시 `open_link`로 브라우저 열기, 상단 새로고침 버튼(`↻ Refresh`) 및 마지막 확인 시각/에러 배너 표시. `Activity` 탭을 열면 읽지 않은 카운트 초기화.
  - Tauri 커맨드: `get_activity`, `refresh_activity`, `mark_activity_read`, 이벤트 `activity-updated`, `navigate-tab`.

## 구현자 재량 사항
- XML 파싱 크레이트 선택(`roxmltree` 등 의존성 최소화 기준)
- `Activity` 탭 CSS 스타일(기존 `style.css` 톤앤매너에 맞춤)
- 에러 상태 및 빈 목록 안내 문구
