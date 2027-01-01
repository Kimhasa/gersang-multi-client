const symbols = {
  circle: (
    <>
      <circle cx="12" cy="12" r="9" />
    </>
  ),
  sparkles: (
    <>
      <path d="m10 4 2.4 6.6L19 13l-6.6 2.4L10 22l-2.4-6.6L1 13l6.6-2.4ZM19 2v6m-3-3h6" />
    </>
  ),
  eye: (
    <>
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  "eye-off": (
    <>
      <path d="m3 3 18 18M9.5 5.4A12 12 0 0 1 22 12a16 16 0 0 1-3.2 4.3M6.1 6.2A16 16 0 0 0 2 12s3.5 7 10 7q2.7 0 4.9-1.3M10 10a3 3 0 0 0 4 4" />
    </>
  ),
  "send-code": (
    <>
      <path d="M4 14v5h16v-5M12 15V3m-5 5 5-5 5 5" />
    </>
  ),
  "get-code": (
    <>
      <path d="M4 4h16v16H4zM12 4v10m-4-4 4 4 4-4" />
    </>
  ),
  replace: (
    <>
      <path d="M3 7h17m-4-4 4 4-4 4M21 17H4m4-4-4 4 4 4" />
    </>
  ),
  copy: (
    <>
      <rect x="8" y="8" width="13" height="13" rx="2" />
      <path d="M16 5V3H3v13h2" />
    </>
  ),
  paste: (
    <>
      <rect x="8" y="2" width="8" height="5" rx="1" />
      <path d="M8 5H4v16h16V5h-4M8 12h8m-8 4h6" />
    </>
  ),
  keyboard: (
    <>
      <rect x="2" y="5" width="20" height="14" rx="1" />
      <path d="M6 9h.01M10 9h.01M14 9h.01M18 9h.01M6 12h.01M10 12h.01M14 12h.01M18 12h.01M8 15h8" />
    </>
  ),
  home: (
    <>
      <path d="m3 10 9-7 9 7v10H3zM9 20v-7h6v7" />
    </>
  ),
  cafe: (
    <>
      <rect x="2" y="4" width="13" height="10" rx="1" />
      <path d="M8.5 14v5m-4 0h8M18 4h4v15h-4zm2 3v1" />
    </>
  ),
  external: (
    <>
      <path d="M14 3h7v7m0-7L10 14M10 5H4v15h15v-6" />
    </>
  ),
  "circle-arrow-up": (
    <>
      <circle cx="12" cy="12" r="10" />
      <path d="M12 17V7m-5 5 5-5 5 5" />
    </>
  ),
  wrench: (
    <>
      <path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.8-3.8a6 6 0 0 1-8 8l-6.9 6.9a2.1 2.1 0 0 1-3-3l6.9-6.9a6 6 0 0 1 8-8z" />
    </>
  ),
  dash: (
    <>
      <path d="M6 19h12" />
    </>
  ),
  resume: (
    <>
      <path d="m5 5 9 7-9 7zM19 5v14" />
    </>
  ),
  pencil: (
    <>
      <path d="m15 5 4 4M3 21l4.5-1L21 6.5a2.8 2.8 0 0 0-4-4L3.5 16z" />
    </>
  ),
  plus: (
    <>
      <path d="M5 12h14M12 5v14" />
    </>
  ),
  monitor: (
    <>
      <rect x="2" y="3" width="20" height="14" rx="2" />
      <path d="M12 17v4M8 21h8" />
    </>
  ),
  user: (
    <>
      <circle cx="12" cy="7" r="4" />
      <path d="M20 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2" />
    </>
  ),
  cog: (
    <>
      <circle cx="12" cy="12" r="3.5" />
      <path d="M9.5 4 10 2h4l.6 2.3 2.7 1.5 2.2-.6 2 3.5-1.7 1.8v3l1.7 1.8-2 3.5-2.2-.6-2.7 1.5L14 22h-4l-.6-2.3-2.7-1.5-2.2.6-2-3.5 1.7-1.8v-3L2.5 8.7l2-3.5 2.2.6z" />
    </>
  ),
  minus: (
    <>
      <path d="M5 12h14" />
    </>
  ),
  x: (
    <>
      <path d="m6 6 12 12M6 18 18 6" />
    </>
  ),
  "refresh-cw": (
    <>
      <path d="M3 12a9 9 0 0 1 15.4-6.4L21 8M21 3v5h-5M21 12a9 9 0 0 1-15.4 6.4L3 16m5 0H3v5" />
    </>
  ),
  "rotate-cw": (
    <>
      <path d="M21 12a9 9 0 1 1-2.6-6.4L21 8M21 3v5h-5" />
    </>
  ),
  "chevron-down": (
    <>
      <path d="m6 9 6 6 6-6" />
    </>
  ),
  check: (
    <>
      <path d="m20 6-11 11-5-5" />
    </>
  ),
  "triangle-alert": (
    <>
      <path d="M10.4 4a1.8 1.8 0 0 1 3.2 0l8 14a1.8 1.8 0 0 1-1.6 2.6H4A1.8 1.8 0 0 1 2.4 18zM12 9v4m0 4h.01" />
    </>
  ),
  play: (
    <>
      <path d="M5 4.5a1.5 1.5 0 0 1 2.3-1.3l13 7.5a1.5 1.5 0 0 1 0 2.6l-13 7.5A1.5 1.5 0 0 1 5 19.5Z" />
    </>
  ),
  pause: (
    <>
      <rect x="5" y="4" width="4" height="16" rx="1" />
      <rect x="15" y="4" width="4" height="16" rx="1" />
    </>
  ),
  square: (
    <>
      <rect x="3" y="3" width="18" height="18" rx="2" />
    </>
  ),
  "log-in": (
    <>
      <path d="M14 3h5a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-5M3 12h12m-5-5 5 5-5 5" />
    </>
  ),
  "circle-play": (
    <>
      <circle cx="12" cy="12" r="10" />
      <path d="M10 8l6 4-6 4z" />
    </>
  ),
  "circle-x": (
    <>
      <circle cx="12" cy="12" r="10" />
      <path d="m9 9 6 6m0-6-6 6" />
    </>
  ),
  loader: (
    <>
      <path d="M12 2v4m7-1-3 3m6 4h-4m1 7-3-3m-4 6v-4m-7 1 3-3m-6-4h4M5 5l3 3" />
    </>
  ),
  "arrow-left": (
    <>
      <path d="M19 12H5m7-7-7 7 7 7" />
    </>
  ),
  restore: (
    <>
      <path d="M8 8V4h12v12h-4M4 8h12v12H4z" />
    </>
  ),
  users: (
    <>
      <circle cx="9" cy="7" r="4" />
      <path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M22 21v-2a4 4 0 0 0-3-3.9M16 3.1a4 4 0 0 1 0 7.8" />
    </>
  ),
  "user-plus": (
    <>
      <circle cx="9" cy="7" r="4" />
      <path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M19 8v6m-3-3h6" />
    </>
  ),
  folder: (
    <>
      <path d="M2 18V5a2 2 0 0 1 2-2h5l3 3h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2Z" />
    </>
  ),
  "folder-open": (
    <>
      <path d="M20 10V8a2 2 0 0 0-2-2h-6L9 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h14a2 2 0 0 0 2-1.5L22 10H7a2 2 0 0 0-2 1.5L3 19" />
    </>
  ),
  download: (
    <>
      <path d="M12 3v12m-5-5 5 5 5-5M3 16v3a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-3" />
    </>
  ),
  globe: (
    <>
      <circle cx="12" cy="12" r="10" />
      <ellipse cx="12" cy="12" rx="4.5" ry="10" />
      <path d="M2 12h20" />
    </>
  ),
  sliders: (
    <>
      <path d="M3 7h4m4 0h10M3 17h10m4 0h4" />
      <circle cx="9" cy="7" r="2" />
      <circle cx="15" cy="17" r="2" />
    </>
  ),
  "trash-2": (
    <>
      <path d="M3 6h18m-2 0-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6m4 0V3a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v3m-5 4v8m4-8v8" />
    </>
  ),
  "search-check": (
    <>
      <circle cx="11" cy="11" r="8" />
      <path d="m21 21-4.4-4.4M8 11l2 2 4-4" />
    </>
  ),
};
export type SymbolName = keyof typeof symbols;
export function Icon({ name }: { name: SymbolName }) {
  return (
    <svg className={name} viewBox="0 0 24 24" aria-hidden="true">
      {symbols[name]}
    </svg>
  );
}
export const labelIcons: Record<string, SymbolName> = {
  "암호 자동 생성": "sparkles",
  "암호 표시": "eye",
  내보내기: "send-code",
  가져오기: "get-code",
  붙여넣기: "paste",
  "설정 코드 복사": "copy",
  "코드 확인": "search-check",
  "6개 항목 덮어쓰기": "replace",
  "단축키 변경": "keyboard",
  "내 PC": "home",
  PC방: "cafe",
  "로그인 정보 삭제": "trash-2",
  "설치 재개": "resume",
  "설치 중단": "square",
  "게임 설치": "download",
  설치: "download",
  실행: "play",
  "클라 전체 실행": "play",
  "창 전환": "monitor",
  "설치 페이지 열기": "external",
  업데이트: "download",
  "다시 시작": "rotate-cw",
  로그인: "log-in",
  생성: "plus",
  "다시 시도": "rotate-cw",
  취소: "x",
  "폴더 선택": "folder-open",
  "계정 등록": "user-plus",
  "계정 정보 수정": "pencil",
  "패치 적용": "circle-arrow-up",
  "파일 복구": "wrench",
  "패치 다운로드": "download",
  다운로드: "download",
  "일시 정지": "pause",
  "다운로드 재개": "resume",
  "검사 재개": "resume",
  등록: "plus",
  추가: "plus",
  "폴더 변경": "folder-open",
  "폴더 삭제": "trash-2",
  검사: "search-check",
  "기존 폴더 사용": "folder-open",
  "바로가기 추가": "plus",
};
export const kinds: Record<string, string> = {
  실행: "run",
  취소: "neutral",
  "창 전환": "neutral",
  로그인: "fix",
  "계정 정보 수정": "fix",
  "다시 시도": "fix",
  "일시 정지": "neutral",
};
