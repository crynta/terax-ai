"use strict";

const DEVICE_KEY = "terax-remote-device";
const PENDING_KEY = "terax-remote-pairing";
const PREFS_KEY = "terax-remote-prefs";
// A watch waits this long on Terax for a change before it is renewed.
const WATCH_WAIT_MS = 20000;
// Past the wait, how long a watch may take before the link counts as lost.
const WATCH_SLACK_MS = 15000;
const RETRY_MS = [1000, 2000, 4000, 8000, 15000];
const SCREEN_LINES = 400;
const LIVE_PLACEHOLDER = "Type into the terminal";
const CLASSIC_PLACEHOLDER = "Reply or command";
const MAC_INTERVAL_MS = 2500;
const MAC_ALERT_INTERVAL_MS = 10000;
// MenuTools decides a finish a few seconds after the agent stops (its idle hold plus a poll), so an
// idle it reports sooner than this after Terax saw the finish is from before it, not a check.
const MAC_SETTLE_MS = 8000;
// A menu that is still on screen this long after its answer was sent can be answered again.
const MENU_RETRY_MS = 8000;
const DURATIONS = [
  [0, "No limit"],
  [15, "15 min"],
  [30, "30 min"],
  [60, "1 hour"],
  [120, "2 hours"],
  [300, "5 hours"],
];

// Icons from @hugeicons/core-free-icons (MIT), the set Terax uses. Each is the inner markup of a 24x24 stroke SVG.
const ICONS = {
  copy: '<path d="M9 15C9 12.1716 9 10.7574 9.87868 9.87868C10.7574 9 12.1716 9 15 9L16 9C18.8284 9 20.2426 9 21.1213 9.87868C22 10.7574 22 12.1716 22 15V16C22 18.8284 22 20.2426 21.1213 21.1213C20.2426 22 18.8284 22 16 22H15C12.1716 22 10.7574 22 9.87868 21.1213C9 20.2426 9 18.8284 9 16L9 15Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M16.9999 9C16.9975 6.04291 16.9528 4.51121 16.092 3.46243C15.9258 3.25989 15.7401 3.07418 15.5376 2.90796C14.4312 2 12.7875 2 9.5 2C6.21252 2 4.56878 2 3.46243 2.90796C3.25989 3.07417 3.07418 3.25989 2.90796 3.46243C2 4.56878 2 6.21252 2 9.5C2 12.7875 2 14.4312 2.90796 15.5376C3.07417 15.7401 3.25989 15.9258 3.46243 16.092C4.51121 16.9528 6.04291 16.9975 9 16.9999" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  keyboard: '<path d="M2.5 12C2.5 8.71252 2.5 7.06878 3.40796 5.96243C3.57418 5.75989 3.75989 5.57418 3.96243 5.40796C5.06878 4.5 6.71252 4.5 10 4.5H14C17.2875 4.5 18.9312 4.5 20.0376 5.40796C20.2401 5.57418 20.4258 5.75989 20.592 5.96243C21.5 7.06878 21.5 8.71252 21.5 12C21.5 15.2875 21.5 16.9312 20.592 18.0376C20.4258 18.2401 20.2401 18.4258 20.0376 18.592C18.9312 19.5 17.2875 19.5 14 19.5H10C6.71252 19.5 5.06878 19.5 3.96243 18.592C3.75989 18.4258 3.57418 18.2401 3.40796 18.0376C2.5 16.9312 2.5 15.2875 2.5 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M6.5 9H7M10 9H10.5M13.5 9H14M17 9H17.5M6.5 12H7M10 12H10.5M13.5 12H14M17 12H17.5M8.5 15.5H15.5" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  send: '<path d="M12 20V4M12 4L6 10M12 4L18 10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2"/>',
  arrowUp: '<path d="M12 19V5M12 5L6.5 10.5M12 5L17.5 10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  arrowDown: '<path d="M12 5V19M12 19L6.5 13.5M12 19L17.5 13.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  arrowLeft: '<path d="M19 12H5M5 12L10.5 6.5M5 12L10.5 17.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  arrowRight: '<path d="M5 12H19M19 12L13.5 6.5M19 12L13.5 17.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  backspace: '<path d="M8.6 5H19C20.1 5 21 5.9 21 7V17C21 18.1 20.1 19 19 19H8.6L3 12L8.6 5Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.6"/><path d="M11.5 9.5L16.5 14.5M16.5 9.5L11.5 14.5" stroke="currentColor" stroke-linecap="round" stroke-width="1.6"/>',
  enter: '<path d="M19 5V11C19 12.7 17.7 14 16 14H5M5 14L9.5 9.5M5 14L9.5 18.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  close: '<path d="M18 6L6 18M6 6L18 18" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/>',
  plus: '<path d="M12 4V20M20 12H4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  settings: '<path d="M3 7H13M17 7H21M3 17H7M11 17H21" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M15 9C16.1046 9 17 8.10457 17 7C17 5.89543 16.1046 5 15 5C13.8954 5 13 5.89543 13 7C13 8.10457 13.8954 9 15 9Z" stroke="currentColor" stroke-width="1.5"/><path d="M9 19C10.1046 19 11 18.1046 11 17C11 15.8954 10.1046 15 9 15C7.89543 15 7 15.8954 7 17C7 18.1046 7.89543 19 9 19Z" stroke="currentColor" stroke-width="1.5"/>',
  check: '<path d="M5 14L8.5 17.5L19 6.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  refresh: '<path d="M20.4879 15C19.2524 18.4956 15.9187 21 12 21C7.02943 21 3 16.9706 3 12C3 7.02943 7.02943 3 12 3C15.7292 3 18.9286 5.26806 20.2941 8.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M15 9H18C19.4142 9 20.1213 9 20.5607 8.56066C21 8.12132 21 7.41421 21 6V3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  terminal: '<path d="M15 4H9C5.70017 4 4.05025 4 3.02513 5.02513C2 6.05025 2 7.70017 2 11V13C2 16.2998 2 17.9497 3.02513 18.9749C4.05025 20 5.70017 20 9 20H15C18.2998 20 19.9497 20 20.9749 18.9749C22 17.9497 22 16.2998 22 13V11C22 7.70017 22 6.05025 20.9749 5.02513C19.9497 4 18.2998 4 15 4Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M2.5 8H21.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M12 16H16" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M7 12L8.22654 13.0572C8.74218 13.5016 9 13.7239 9 14C9 14.2761 8.74218 14.4984 8.22654 14.9428L7 16" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  sessions: '<path d="M13.427 8.08396C12.8007 5.84272 12.3226 4 11.0004 4C9.67824 4 9.19964 5.84274 8.5731 8.08399C8.31853 8.99465 8.19125 9.44998 7.82042 9.82077C7.4496 10.1916 6.99434 10.3188 6.08381 10.5732C3.84273 11.1995 2 11.6775 2 13C2 14.3225 3.84273 14.8005 6.08381 15.4268C6.99434 15.6812 7.4496 15.8084 7.82042 16.1792C8.19125 16.55 8.31853 17.0054 8.5731 17.916C9.19964 20.1573 9.67824 22 11.0004 22C12.3226 22 12.8007 20.1573 13.427 17.916C13.6815 17.0054 13.8087 16.5501 14.1795 16.1793C14.5504 15.8085 15.0056 15.6812 15.9162 15.4268C18.1573 14.8005 20 14.3225 20 13C20 11.6775 18.1573 11.1995 15.9162 10.5732C15.0056 10.3188 14.5504 10.1915 14.1795 9.8207C13.8087 9.44986 13.6815 8.99456 13.427 8.08396Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M19.5 2.9375V4.5M19.5 4.5V6.0625M19.5 4.5H18.25M19.5 4.5H20.75M22 4.5L21.548 4.34934C20.8497 4.11658 20.5006 4.00019 20.2502 3.74981C19.9998 3.49942 19.8834 3.15027 19.6507 2.45198L19.5 2L19.3493 2.45198C19.1166 3.15027 19.0002 3.49942 18.7498 3.74981C18.4994 4.00019 18.1503 4.11658 17.452 4.34934L17 4.5L17.452 4.65066C18.1503 4.88342 18.4994 4.99981 18.7498 5.25019C19.0002 5.50058 19.1166 5.84973 19.3493 6.54802L19.5 7L19.6507 6.54802C19.8834 5.84973 19.9998 5.50058 20.2502 5.25019C20.5006 4.99981 20.8497 4.88342 21.548 4.65066L22 4.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  mac: '<path d="M20.4999 16.5V8.5C20.4999 6.14298 20.4999 4.96447 19.7676 4.23223C19.0354 3.5 17.8569 3.5 15.4999 3.5H8.49988C6.14286 3.5 4.96434 3.5 4.23211 4.23223C3.49988 4.96447 3.49988 6.14298 3.49988 8.5V16.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M21.9841 20.5H2.01567C1.63273 20.5 1.38367 20.1088 1.55493 19.7764L3.49988 16.5H20.4999L22.4448 19.7764C22.6161 20.1088 22.367 20.5 21.9841 20.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  claude: '<path d="M13 12L18.5 5M7.63965 3L12.5 12L13.6865 3M4.48381 6.71679L11.9872 12M3 12L11.9872 12.473M12.2244 13.177L7 20M4.84194 16.8682L11.2824 12.9758M11.5 21L12.665 13.177M21 14L13.1846 12.668M21 10.5788L13 12.3223M16.779 19.646L12.8876 13.3772M19.3566 18.207L13.313 12.9893" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  codex: '<path d="M11.7453 14.85L6.90436 12V7C6.90436 4.79086 8.72949 3 10.9809 3C12.3782 3 13.6113 3.6898 14.3458 4.74128" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.59961 19.1791C10.3266 20.2757 11.5866 21.0008 13.0192 21.0008C15.2707 21.0008 17.0958 19.21 17.0958 17.0008V12.0008L12.1612 9.0957" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.45166 13.5L9.45123 7.66938L13.8642 5.16938C15.814 4.06481 18.3072 4.72031 19.4329 6.63348C20.1593 7.86806 20.1388 9.32466 19.5089 10.4995" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M4.48963 13.4993C3.8595 14.6742 3.83887 16.131 4.56539 17.3657C5.6911 19.2789 8.18428 19.9344 10.1341 18.8298L14.5471 16.3298L14.643 10.7344" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M17.0959 17.6309C18.4415 17.5734 19.7295 16.8634 20.4529 15.634C21.5786 13.7209 20.9106 11.2745 18.9608 10.1699L14.5478 7.66992L9.48907 10.4255" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M6.90454 6.36938C5.55865 6.42662 4.27032 7.13672 3.54684 8.3663C2.42113 10.2795 3.08917 12.7258 5.03896 13.8304L9.45196 16.3304L14.5 13.5807" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  cursor: '<path fill="currentColor" fill-opacity="0.35" d="M12 2.2 20.5 7.1v9.8L12 21.8 3.5 16.9V7.1Z"/><path fill="currentColor" d="M3.5 7.1h17L12 21.8Z"/><path stroke="currentColor" stroke-linejoin="round" stroke-width="1.5" d="M12 2.2 20.5 7.1v9.8L12 21.8 3.5 16.9V7.1Z"/>',
  antigravity: '<path d="M3 12C7.97056 12 12 7.97056 12 3C12 7.97056 16.0294 12 21 12C16.0294 12 12 16.0294 12 21C12 16.0294 7.97056 12 3 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  gemini: '<path d="M3 12C7.97056 12 12 7.97056 12 3C12 7.97056 16.0294 12 21 12C16.0294 12 12 16.0294 12 21C12 16.0294 7.97056 12 3 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  opencode: '<path d="M16 6.99998L19.0664 9.64296C20.3554 10.7541 21 11.3096 21 12C21 12.6903 20.3555 13.2459 19.0664 14.357L16 17" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M8 6.99998L4.93365 9.64296C3.64455 10.7541 3 11.3096 3 12C3 12.6903 3.64455 13.2459 4.93365 14.357L8 17" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  grok: '<path d="M7 9H3L12 22H16L7 9Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M6.14913 17.5016L3.00024 22H7.00024L8.13808 20.3745L6.14913 17.5016Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M12.9008 13.5706L21.0002 2H17.0002L10.9119 10.6976L12.9008 13.5706Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M18 10.2095V22H21V5.92383L18 10.2095Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  qwen: '<path d="M9 2H12.5L14 4.5H19.13L20.5 7M22 14.5L20.3545 17.163H17.8782L15.0001 22H11.7825M5 20L3.5 17.5L4.5 14.5L2 9.5L4 7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M19.1901 9.66219L20.5001 7.0008H9.99996L11 5.0004L8.99996 2.0004L6.74874 7.0008H4.00006L8.99996 17.0004H5.99996L4.99996 20.0004H10.5L11.7516 22.0004L17.4017 12.0659L18.9401 14.5004H22L19.1901 9.66219Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M12.0001 15.5L9.00006 10H15.0001L12.0001 15.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  copilot: '<path d="M13.8461 4C14.6683 4 15.3801 4.62364 15.5584 5.50016L15.7715 6.54763C16.0037 7.68837 16.93 8.5 18 8.5H11.3827M11.3827 8.5L10.3116 13.2894C9.98567 14.5945 8.90024 15.5 7.66156 15.5H4.83224C3.62479 15.5 2.74786 14.246 3.06556 12.9738L4.44552 6.94753C4.88008 5.20729 6.32731 4 7.97888 4H13.8461C13.0551 4 12.362 4.57821 12.1539 5.41168L11.3827 8.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M10.1539 20C9.33175 20 8.61992 19.3764 8.44158 18.4998L8.22845 17.4524C7.99635 16.3116 7.06995 15.5 6 15.5L12.6173 15.5M12.6173 15.5L13.6884 10.7106C14.0143 9.40546 15.0998 8.5 16.3384 8.5L19.1678 8.5C20.3752 8.5 21.2521 9.75395 20.9344 11.0262L19.5545 17.0525C19.1199 18.7927 17.6727 20 16.0211 20L10.1539 20C10.9449 20 11.638 19.4218 11.8461 18.5883L12.6173 15.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  kimi: '<path d="M19.5 4.5H20.5M21 4.5C21 5.05228 20.5523 5.5 20 5.5H19V4.5C19 3.94772 19.4477 3.5 20 3.5C20.5523 3.5 21 3.94772 21 4.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M5.5 6H3V20.5H5.5V17L7.75574 14.7443L13.8256 19.5669C14.586 20.1711 15.5287 20.5 16.5 20.5V17.5C15.8521 17.5 15.2228 17.283 14.7126 16.8836L9.61064 12.8894L16.5 6H13L5.5 13.5V6Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  pi: '<path fill="currentColor" fill-rule="evenodd" transform="scale(0.03)" d="M165.29 165.29H517.36V400H400V517.36H282.65V634.72H165.29ZM282.65 282.65V400H400V282.65Z"/><path fill="currentColor" transform="scale(0.03)" d="M517.36 400H634.72V634.72H517.36Z"/>',
  agent: '<path d="M18.4737 15.5215C18.4795 15.4928 18.5205 15.4928 18.5263 15.5215C18.8302 17.0081 19.9919 18.1698 21.4785 18.4737C21.5072 18.4795 21.5072 18.5205 21.4785 18.5263C19.9919 18.8302 18.8302 19.9919 18.5263 21.4785C18.5205 21.5072 18.4795 21.5072 18.4737 21.4785C18.1698 19.9919 17.0081 18.8302 15.5215 18.5263C15.4928 18.5205 15.4928 18.4795 15.5215 18.4737C17.0081 18.1698 18.1698 17.0081 18.4737 15.5215Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M3 7.5H20" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M12.5 20.5H10.5C6.72876 20.5 4.84315 20.5 3.67157 19.3284C2.5 18.1569 2.5 16.2712 2.5 12.5V10.5C2.5 6.72876 2.5 4.84315 3.67157 3.67157C4.84315 2.5 6.72876 2.5 10.5 2.5H12.5C16.2712 2.5 18.1569 2.5 19.3284 3.67157C20.5 4.84315 20.5 6.72876 20.5 10.5V12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  awake: '<path d="M18.2505 10.5H19.6403C21.4918 10.5 22.0421 10.7655 21.9975 12.0838C21.9237 14.2674 20.939 16.8047 17 17.5" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M5.94627 20.6145C2.57185 18.02 2.07468 14.3401 2.00143 10.5001C1.96979 8.8413 2.45126 8.5 4.65919 8.5H15.3408C17.5487 8.5 18.0302 8.8413 17.9986 10.5001C17.9253 14.3401 17.4281 18.02 14.0537 20.6145C13.0934 21.3528 12.2831 21.5 10.9194 21.5H9.08064C7.71686 21.5 6.90658 21.3528 5.94627 20.6145Z" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M11.3089 2.5C10.7622 2.83861 10.0012 4 10.0012 5.5M7.53971 4C7.53971 4 7 4.5 7 5.5M14.0012 4C13.7279 4.1693 13.5 5 13.5 5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  lid: '<path d="M1.99609 17.8182C1.99609 17.7549 1.99609 17.7232 1.998 17.6965C2.02461 17.3245 2.32056 17.0285 2.69259 17.0019C2.71931 17 2.75096 17 2.81428 17H21.1779C21.2412 17 21.2729 17 21.2996 17.0019C21.6716 17.0285 21.9676 17.3245 21.9942 17.6965C21.9961 17.7232 21.9961 17.7549 21.9961 17.8182C21.9961 17.987 21.9961 18.0714 21.991 18.1427C21.92 19.1348 21.1309 19.9239 20.1388 19.9949C20.0675 20 19.9831 20 19.8143 20H4.17791C4.00908 20 3.92466 20 3.85342 19.9949C2.86133 19.9239 2.07214 19.1348 2.00119 18.1427C1.99609 18.0714 1.99609 17.987 1.99609 17.8182Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M3.49609 17V10C3.49609 7.17157 3.49609 5.75736 4.37477 4.87868C5.25345 4 6.66767 4 9.49609 4H14.4961C17.3245 4 18.7387 4 19.6174 4.87868C20.4961 5.75736 20.4961 7.17157 20.4961 10V17" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  lowPower: '<path d="M7.64584 15.7108C7.23279 14.8966 7 13.9755 7 13C7 9.78484 9.5 7.5 13 7C17.0817 6.4169 18.8333 4.16667 20 3C23.5 16 17 19 13 19C11.9071 19 10.8825 18.7078 10 18.1973" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M3 21C3.5 18 5.45791 16.1355 10 15C13.2167 14.1958 15.4634 12.1791 17 10.0549" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  vpn: '<path d="M18.7088 3.49534C16.8165 2.55382 14.5009 2 12 2C9.4991 2 7.1835 2.55382 5.29116 3.49534C4.36318 3.95706 3.89919 4.18792 3.4496 4.91378C3 5.63965 3 6.34248 3 7.74814V11.2371C3 16.9205 7.54236 20.0804 10.173 21.4338C10.9067 21.8113 11.2735 22 12 22C12.7265 22 13.0933 21.8113 13.8269 21.4338C16.4576 20.0804 21 16.9205 21 11.2371L21 7.74814C21 6.34249 21 5.63966 20.5504 4.91378C20.1008 4.18791 19.6368 3.95706 18.7088 3.49534Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  spoof: '<path d="M8.62814 12.6736H8.16918C6.68545 12.6736 5.94358 12.6736 5.62736 12.1844C5.31114 11.6953 5.61244 11.0138 6.21504 9.65083L8.02668 5.55323C8.57457 4.314 8.84852 3.69438 9.37997 3.34719C9.91142 3 10.5859 3 11.935 3H14.0244C15.6632 3 16.4826 3 16.7916 3.53535C17.1007 4.0707 16.6942 4.78588 15.8811 6.21623L14.8092 8.10188C14.405 8.81295 14.2029 9.16849 14.2057 9.45952C14.2094 9.83775 14.4105 10.1862 14.7354 10.377C14.9854 10.5239 15.3927 10.5239 16.2074 10.5239C17.2373 10.5239 17.7523 10.5239 18.0205 10.7022C18.3689 10.9338 18.5513 11.3482 18.4874 11.7632C18.4382 12.0826 18.0918 12.4656 17.399 13.2317L11.8639 19.3523C10.7767 20.5545 10.2331 21.1556 9.86807 20.9654C9.50303 20.7751 9.67833 19.9822 10.0289 18.3962L10.7157 15.2896C10.9826 14.082 11.1161 13.4782 10.7951 13.0759C10.4741 12.6736 9.85877 12.6736 8.62814 12.6736Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  sleepDone: '<path d="M21.5 14.0784C20.3003 14.7189 18.9301 15.0821 17.4751 15.0821C12.7491 15.0821 8.91792 11.2511 8.91792 6.52506C8.91792 5.07005 9.28105 3.69993 9.92163 2.50024C5.66765 3.44918 2.5 7.24825 2.5 11.7894C2.5 17.0466 6.76204 21.3087 12.0192 21.3087C16.5611 21.3087 20.36 18.1414 21.5 14.0784Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M14 3H18L14 7H18" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  wakeDone: '<path fill="currentColor" fill-rule="evenodd" transform="scale(0.046875)" d="M312.61 70.10 C316.05 66.62 319.30 62.89 323.52 60.28 C347.12 45.62 376.31 50.04 397.06 67.65 C403.40 73.04 410.27 79.67 413.22 87.64 C418.22 101.15 420.37 115.02 420.16 129.45 C420.10 133.52 419.73 137.51 419.39 141.56 C419.31 142.57 418.99 143.58 418.97 144.59 C418.96 144.96 419.22 145.29 419.24 145.65 C421.38 142.51 423.49 139.09 424.82 135.50 C425.63 133.30 426.20 130.97 427.12 128.84 C427.28 128.99 427.54 129.00 427.72 129.13 C429.43 130.38 432.63 137.58 433.54 139.74 C442.49 160.90 441.79 187.88 443.25 210.62 C443.98 221.93 445.49 233.22 445.73 244.55 C446.09 261.67 443.32 280.23 451.34 296.06 C451.53 293.64 450.92 291.24 450.63 288.77 C450.45 287.17 450.40 285.54 450.23 283.93 C449.58 277.99 450.12 271.49 451.34 265.67 C451.49 265.88 451.77 265.95 451.95 266.13 C452.40 266.59 453.89 271.31 454.37 272.34 C456.38 276.60 458.61 280.77 460.39 285.14 C462.80 291.02 465.60 296.75 467.85 302.71 C478.20 330.15 489.40 371.58 467.26 396.00 C457.34 406.94 442.58 411.93 429.54 418.06 C421.50 421.84 413.88 426.45 405.91 430.29 C402.77 431.80 399.90 433.97 396.82 435.54 C388.50 439.78 380.61 444.95 372.59 449.76 C355.48 460.02 343.40 470.54 321.70 466.65 C316.48 465.71 312.04 463.23 307.16 461.38 C302.51 459.62 297.96 457.39 293.23 455.87 C285.93 453.51 278.76 450.78 271.42 448.55 C268.37 447.62 265.36 446.57 262.33 445.62 C260.52 445.05 258.69 444.57 256.88 443.97 C256.50 443.85 256.35 443.44 256.06 443.26 C256.75 439.01 257.46 434.88 256.84 430.54 C254.47 413.91 240.10 403.82 225.38 398.65 C219.81 396.70 213.24 394.88 207.34 395.40 C210.27 396.31 213.30 397.08 216.29 397.81 C219.58 398.61 222.85 400.12 225.98 401.37 C229.24 402.67 232.06 404.66 235.07 406.40 C237.55 407.83 239.70 409.81 241.73 411.81 C249.81 419.74 251.76 429.97 247.79 440.47 C247.58 440.45 247.40 440.68 247.19 440.69 C245.88 440.80 239.74 438.18 238.10 437.62 C227.55 433.98 216.75 429.69 207.20 423.84 C201.45 420.31 194.89 416.97 192.06 410.42 C187.54 399.97 191.49 387.44 197.56 378.44 C198.07 377.68 199.75 374.83 200.54 374.62 C202.06 374.20 204.93 374.80 206.60 374.92 C210.42 375.21 214.27 375.40 218.11 375.61 C229.77 376.27 241.59 376.70 253.24 375.60 C261.74 374.81 270.10 373.14 278.08 370.19 C281.43 368.96 284.52 367.19 287.77 365.79 C289.11 365.22 290.51 363.56 292.02 363.47 C293.53 363.37 295.40 364.39 296.86 364.73 C300.90 365.69 304.98 366.59 308.98 367.67 C310.74 368.15 312.64 368.30 314.43 368.62 C319.65 369.57 324.91 370.17 330.18 370.73 C354.91 373.38 388.47 370.58 407.12 352.17 C410.70 348.64 413.92 344.38 415.77 339.66 C418.14 333.61 418.70 327.25 419.62 320.88 C421.14 310.24 422.37 299.50 423.17 288.77 C423.65 282.31 424.32 275.86 424.80 269.39 C426.18 250.87 426.39 232.21 426.31 213.65 C426.28 208.40 426.19 203.15 426.09 197.90 C426.05 195.56 426.24 192.94 425.80 190.63 C425.73 190.31 425.38 190.09 425.29 189.77 C422.23 196.49 422.43 205.72 421.89 213.05 C421.75 215.00 421.75 219.42 421.05 221.06 C420.91 221.40 420.60 221.66 420.45 222.00 C417.86 212.76 415.82 203.40 412.81 194.27 C411.40 189.98 409.84 185.52 407.12 181.88 C407.12 182.02 406.84 182.02 406.80 182.15 C406.50 183.04 409.28 192.50 409.59 194.27 C411.00 202.31 412.42 210.36 413.23 218.50 C415.74 243.70 414.82 269.16 411.47 294.23 C410.25 303.38 409.14 312.93 405.47 321.49 C403.44 326.21 399.52 330.53 395.61 333.78 C388.58 339.63 380.72 344.80 371.98 347.69 C367.97 349.02 363.53 349.46 359.70 351.17 C369.35 351.99 378.68 350.22 387.73 346.95 C389.33 346.38 396.78 342.39 397.43 342.35 C397.64 342.34 397.82 342.64 398.03 342.59 C392.01 355.59 377.03 358.80 364.11 360.15 C352.42 361.38 340.53 359.74 328.97 358.16 C324.08 357.49 319.02 356.81 314.43 354.93 C311.96 353.92 309.31 352.08 307.65 349.96 C304.67 346.17 303.11 341.90 302.13 337.24 C300.93 331.55 301.41 325.45 301.39 319.67 C301.36 309.58 301.44 299.47 301.27 289.38 C300.70 256.47 300.11 223.55 299.71 190.63 C299.63 183.77 299.55 176.90 299.41 170.03 C299.33 165.97 299.63 161.63 298.68 157.70 C294.86 185.11 291.53 212.63 289.98 240.31 C289.29 252.79 288.70 265.37 288.83 277.87 C288.89 283.93 288.91 289.99 289.09 296.04 C289.34 304.16 290.82 318.33 287.17 325.56 C279.55 340.67 261.48 349.65 245.65 352.99 C248.81 354.38 243.48 352.62 246.39 353.60 C247.49 353.97 249.06 353.72 250.21 353.72 C258.91 353.72 267.16 351.02 275.05 347.63 C276.98 346.80 281.47 343.58 282.93 343.26 C283.16 343.20 283.41 343.36 283.64 343.30 C276.28 358.80 252.95 367.37 236.89 367.91 C229.05 368.17 221.44 367.28 213.87 365.43 C211.50 364.85 208.75 364.50 206.61 363.29 C205.71 362.78 204.80 361.51 204.17 360.71 C201.53 357.39 199.66 353.57 198.95 349.36 C197.77 342.41 197.88 335.18 197.55 328.15 C197.10 318.45 196.46 308.76 195.85 299.07 C194.22 273.59 191.74 248.18 189.57 222.74 C188.65 212.03 187.57 201.33 186.58 190.63 C186.03 184.58 185.73 178.49 184.79 172.48 C183.97 177.44 184.15 182.58 184.11 187.60 C184.04 195.88 184.12 204.16 184.29 212.44 C184.88 241.53 186.48 270.60 186.88 299.68 C186.98 306.75 187.10 313.81 187.10 320.88 C187.10 325.94 187.22 331.04 186.28 336.03 C185.40 340.75 183.55 344.95 180.63 348.75 C175.15 355.87 162.96 361.78 154.50 364.04 C151.04 364.96 147.12 364.89 143.90 366.32 C155.18 367.73 163.39 366.40 173.88 362.28 C176.38 361.30 178.80 359.96 181.15 358.67 C182.07 358.17 183.16 357.12 184.18 356.89 C184.38 356.85 184.59 357.03 184.79 356.97 C184.05 363.08 180.08 367.42 174.92 370.56 C159.23 380.11 129.32 376.76 116.33 363.57 C115.00 362.23 111.76 358.41 111.40 356.63 C110.83 353.88 111.16 349.84 111.03 346.93 C110.62 337.44 110.33 327.95 109.89 318.46 C108.43 287.17 107.65 255.84 106.01 224.56 C105.53 215.48 105.31 206.38 104.93 197.30 C104.77 193.41 104.84 189.44 104.21 185.61 C103.17 187.70 102.97 190.12 102.64 192.45 C101.98 197.30 101.27 202.11 100.78 206.99 C97.16 243.02 97.90 279.27 98.48 315.43 C98.56 320.51 98.61 325.60 98.76 330.68 C98.94 336.50 99.82 343.19 97.68 348.75 C95.32 354.87 89.34 359.25 84.03 362.68 C84.31 362.68 84.55 362.97 84.83 362.96 C85.84 362.93 86.94 362.24 87.86 361.85 C89.97 360.96 91.97 359.95 93.91 358.71 C95.36 357.79 96.64 356.20 98.15 355.45 C98.34 355.36 98.58 355.48 98.76 355.39 C99.10 362.99 95.35 369.04 87.25 369.47 C84.42 369.62 81.60 369.05 78.77 369.05 C75.52 369.04 72.33 369.70 69.08 369.56 C56.42 369.04 47.59 362.37 41.81 351.44 C38.51 345.19 36.69 338.12 35.45 331.18 C31.43 308.79 32.86 285.99 32.60 263.33 C32.39 244.33 31.73 225.39 32.33 206.38 C32.85 190.25 34.04 173.86 39.31 158.52 C44.65 142.98 60.53 126.75 76.35 121.96 C85.61 119.15 96.29 118.43 104.08 125.20 C105.91 126.80 107.29 129.03 108.69 130.66 C108.79 130.41 109.16 130.31 109.22 130.05 C109.49 128.88 109.47 127.61 109.62 126.42 C109.90 124.19 110.35 121.94 110.84 119.75 C112.29 113.26 114.94 107.44 118.01 101.58 C120.00 97.79 123.04 94.23 126.02 91.20 C141.59 75.35 166.84 69.19 187.21 79.10 C190.05 80.48 193.16 82.74 195.14 85.22 C196.33 86.72 197.43 88.29 198.72 89.65 C200.19 87.26 201.23 84.59 202.71 82.19 C207.54 74.41 212.63 67.33 219.32 61.00 C242.47 39.12 278.48 39.95 302.92 59.02 C306.92 62.14 309.45 66.37 312.61 70.10 Z M385.06 426.90 C385.16 426.88 385.21 427.07 385.31 427.07 C386.36 427.07 392.46 422.69 393.79 421.86 C399.40 418.40 404.92 414.69 410.76 411.62 C416.71 408.50 422.69 405.10 428.93 402.57 C432.90 400.96 437.63 399.28 441.05 397.17 C437.36 397.57 433.74 398.93 430.14 400.03 C419.97 403.15 410.37 407.53 401.67 413.69 C398.98 415.60 396.45 417.73 393.79 419.67 C390.78 421.86 387.68 424.29 385.06 426.90 Z M278.08 61.34 C278.99 62.72 280.52 63.95 281.72 65.27 C283.70 67.47 285.78 69.91 287.24 72.50 C293.86 84.31 295.50 95.99 294.55 109.45 C294.23 113.94 293.21 118.53 293.23 122.94 C298.90 106.41 303.58 81.64 289.78 67.65 C287.94 65.78 281.25 61.10 278.69 61.15 C278.48 61.15 278.29 61.36 278.08 61.34 Z M173.62 85.83 C175.49 88.63 178.27 90.85 180.21 93.70 C186.66 103.19 188.80 114.46 188.38 125.81 C188.20 130.49 187.05 135.32 187.21 139.92 C189.22 136.11 190.11 131.28 190.76 127.02 C192.75 113.96 193.14 97.73 181.15 89.15 C178.86 87.50 176.32 86.13 173.62 85.83 Z M332.68 414.78 C344.41 422.55 349.20 430.54 348.48 445.07 C348.33 448.07 347.31 451.18 347.44 454.16 C347.45 454.48 347.72 454.74 347.75 455.06 C353.29 443.12 352.87 427.74 341.92 419.02 C339.25 416.89 335.99 415.16 332.68 414.78 Z M90.50 132.47 C96.30 138.75 98.62 145.07 98.52 153.68 C98.48 156.36 97.98 159.02 98.15 161.64 C100.75 153.66 102.72 142.24 96.24 135.50 C95.30 134.52 92.32 131.97 90.89 132.22 C90.73 132.24 90.66 132.48 90.50 132.47 Z M330.18 436.82 C327.61 441.06 326.38 446.43 330.03 450.53 C330.24 450.77 331.04 451.92 331.39 451.92 C331.50 451.92 331.57 451.69 331.67 451.74 C329.57 448.20 328.52 445.00 329.46 440.83 C329.67 439.90 330.42 438.75 330.40 437.81 C330.39 437.47 330.15 437.15 330.18 436.82 Z"/>',
  bell: '<path d="M2.52992 14.7696C2.31727 16.1636 3.268 17.1312 4.43205 17.6134C8.89481 19.4622 15.1052 19.4622 19.5679 17.6134C20.732 17.1312 21.6827 16.1636 21.4701 14.7696C21.3394 13.9129 20.6932 13.1995 20.2144 12.5029C19.5873 11.5793 19.525 10.5718 19.5249 9.5C19.5249 5.35786 16.1559 2 12 2C7.84413 2 4.47513 5.35786 4.47513 9.5C4.47503 10.5718 4.41272 11.5793 3.78561 12.5029C3.30684 13.1995 2.66061 13.9129 2.52992 14.7696Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9 21C9.79613 21.6219 10.8475 22 12 22C13.1525 22 14.2039 21.6219 15 21" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  bellOff: '<path d="M2.52992 14.7696C2.31727 16.1636 3.268 17.1312 4.43205 17.6134C8.89481 19.4622 15.1052 19.4622 19.5679 17.6134C20.732 17.1312 21.6827 16.1636 21.4701 14.7696C21.3394 13.9129 20.6932 13.1995 20.2144 12.5029C19.5873 11.5793 19.525 10.5718 19.5249 9.5C19.5249 5.35786 16.1559 2 12 2C7.84413 2 4.47513 5.35786 4.47513 9.5C4.47503 10.5718 4.41272 11.5793 3.78561 12.5029C3.30684 13.1995 2.66061 13.9129 2.52992 14.7696Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9 21C9.79613 21.6219 10.8475 22 12 22C13.1525 22 14.2039 21.6219 15 21" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path class="slash" d="M3 3L21 21" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  rest: '<path d="M21.5 14.0784C20.3003 14.7189 18.9301 15.0821 17.4751 15.0821C12.7491 15.0821 8.91792 11.2509 8.91792 6.52485C8.91792 5.06986 9.28105 3.69968 9.92163 2.5C5.66765 3.49698 2.5 7.31513 2.5 11.8731C2.5 17.1899 6.8101 21.5 12.1269 21.5C16.6849 21.5 20.503 18.3324 21.5 14.0784Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  folder: '<path d="M8 7H16.75C18.8567 7 19.91 7 20.6667 7.50559C20.9943 7.72447 21.2755 8.00572 21.4944 8.33329C22 9.08996 22 10.1433 22 12.25C22 15.7612 22 17.5167 21.1573 18.7779C20.7926 19.3238 20.3238 19.7926 19.7779 20.1573C18.5167 21 16.7612 21 13.25 21H12C7.28595 21 4.92893 21 3.46447 19.5355C2 18.0711 2 15.714 2 11V7.94427C2 6.1278 2 5.21956 2.38032 4.53806C2.65142 4.05227 3.05227 3.65142 3.53806 3.38032C4.21956 3 5.1278 3 6.94427 3C8.10802 3 8.6899 3 9.19926 3.19101C10.3622 3.62712 10.8418 4.68358 11.3666 5.73313L12 7" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  picture: '<circle cx="7.5" cy="7.5" r="1.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M2.5 12C2.5 7.52166 2.5 5.28249 3.89124 3.89124C5.28249 2.5 7.52166 2.5 12 2.5C16.4783 2.5 18.7175 2.5 20.1088 3.89124C21.5 5.28249 21.5 7.52166 21.5 12C21.5 16.4783 21.5 18.7175 20.1088 20.1088C18.7175 21.5 16.4783 21.5 12 21.5C7.52166 21.5 5.28249 21.5 3.89124 20.1088C2.5 18.7175 2.5 16.4783 2.5 12Z" stroke="currentColor" stroke-width="1.5"/><path d="M5 21C9.37246 15.775 14.2741 8.88406 21.4975 13.5424" stroke="currentColor" stroke-width="1.5"/>',
  pencil: '<path d="M4 20l1-4.2L15.6 5.2a2.1 2.1 0 0 1 3 3L8.2 18.8 4 20Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.8"/><path d="M13.6 7.2l3.2 3.2" stroke="currentColor" stroke-width="1.8"/>',
  eye: '<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.8"/><circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.8"/>',
  chevron: '<path d="M9.00005 6C9.00005 6 15 10.4189 15 12C15 13.5812 9 18 9 18" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  cpu: '<path d="M4 12C4 8.22876 4 6.34315 5.17157 5.17157C6.34315 4 8.22876 4 12 4C15.7712 4 17.6569 4 18.8284 5.17157C20 6.34315 20 8.22876 20 12C20 15.7712 20 17.6569 18.8284 18.8284C17.6569 20 15.7712 20 12 20C8.22876 20 6.34315 20 5.17157 18.8284C4 17.6569 4 15.7712 4 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.5 2V4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M14.5 2V4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.5 20V22" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M14.5 20V22" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M13 9L9 13" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M15 13L13 15" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M22 14.5L20 14.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M4 9.5L2 9.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M4 14.5L2 14.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M22 9.5L20 9.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
};

const VIEWS = ["terminals", "sessions", "mac"];

const $ = (id) => document.getElementById(id);
const els = {
  pillTitle: $("pill-title"),
  waitingCount: $("waiting-count"),
  switcher: $("switcher"),
  switcherList: $("switcher-list"),
  switcherOpen: $("switcher-open"),
  switcherClose: $("switcher-close"),
  keysToggle: $("keys-toggle"),
  pad: $("pad"),
  paste: $("paste"),
  screen: $("screen"),
  wrap: $("screen-wrap"),
  empty: $("empty"),
  toBottom: $("to-bottom"),
  input: $("input"),
  form: $("send-form"),
  send: $("send"),
  toast: $("toast"),
  linkDot: $("link-dot"),
  linkBanner: $("link-banner"),
  linkTitle: $("link-title"),
  linkDetail: $("link-detail"),
  wrapToggle: $("wrap"),
  // Only the view buttons: <body> carries data-view too, and a listener on it ran a view switch
  // (and a refresh) on every tap anywhere on the page.
  views: document.querySelectorAll("button[data-view]"),
  sessionsCount: $("sessions-count"),
  sessionsView: $("sessions-view"),
  lanes: $("lanes"),
  agentCards: $("agent-cards"),
  orbit: $("orbit"),
  dial: $("dial"),
  heroButton: $("hero-button"),
  heroMenu: $("hero-menu"),
  macEmpty: $("mac-empty"),
  macBody: $("mac-body"),
  macCells: $("mac-cells"),
  macSpark: $("mac-spark").querySelector("polyline"),
  macFoot: $("mac-foot"),
  restToggle: $("rest-toggle"),
  tiles: { awake: $("tile-awake"), lid: $("tile-lid"), lowPower: $("tile-lowpower") },
  sleepDone: $("tile-sleepdone"),
  wakeDone: $("tile-wakedone"),
  vpnTile: $("tile-vpn"),
  spoofTile: $("tile-spoof"),
  fresh: document.querySelectorAll(".fresh"),
  helperNote: $("helper-note"),
  lidError: $("lid-error"),
  sheet: $("sheet"),
  sheetTitle: $("sheet-title"),
  sheetOptions: $("sheet-options"),
  sheetCancel: $("sheet-cancel"),
  choices: $("choices"),
  unsent: $("unsent"),
  liveNote: $("live-note"),
  sessionsNews: $("sessions-news"),
  decision: $("decision"),
  chat: $("chat"),
  mode: $("mode"),
  copy: $("copy"),
  settings: $("settings"),
  settingsOpen: $("settings-open"),
  settingsClose: $("settings-close"),
  settingsX: $("settings-x"),
  fontLabel: $("font-label"),
  colorToggle: $("color-toggle"),
  cardsToggle: $("cards-toggle"),
  reflowToggle: $("reflow-toggle"),
  liveToggle: $("live-toggle"),
  answerStyleRow: $("answer-style-row"),
  answerStyleSub: $("answer-style-sub"),
  keysLayoutSub: $("keys-layout-sub"),
  termFontSub: $("term-font-sub"),
  chatFontSub: $("chat-font-sub"),
  chatSample: $("chat-sample"),
  notifyToggle: $("notify-toggle"),
  notifyButton: $("notify-button"),
  notifySub: $("notify-sub"),
  alertPrefs: $("alert-prefs"),
  alertAttention: $("alert-attention"),
  alertFinished: $("alert-finished"),
  alertAgents: $("alert-agents"),
};

function storageGet(store, key) {
  try {
    return store.getItem(key);
  } catch {
    return null;
  }
}

function storageSet(store, key, value) {
  try {
    store.setItem(key, value);
  } catch {}
}

function storageRemove(store, key) {
  try {
    store.removeItem(key);
  } catch {}
}

// The pairing key leaves the address bar at once; it is kept for this tab only
// until pairing settles, so a dropped connection can be retried by reloading.
function takePairingKey(key) {
  if (key) storageSet(sessionStorage, PENDING_KEY, key);
  return storageGet(sessionStorage, PENDING_KEY);
}

// Opened inside Telegram (from Terax's bot): no Telegram script is loaded, so the page talks to
// the app through its documented event bridge. Kept for the tab, since the address is cleared.
const TELEGRAM_KEY = "terax-remote-telegram";
let inTelegram = false;

function telegramPost(eventType, eventData) {
  const data = eventData === undefined ? "" : JSON.stringify(eventData);
  try {
    if (window.TelegramWebviewProxy?.postEvent) window.TelegramWebviewProxy.postEvent(eventType, data);
    else if (typeof window.external?.notify === "function") window.external.notify(JSON.stringify({ eventType, eventData }));
    else if (window.parent !== window) window.parent.postMessage(JSON.stringify({ eventType, eventData }), "https://web.telegram.org");
  } catch {}
}

function enterTelegram(address) {
  if (address.fromTelegram) storageSet(sessionStorage, TELEGRAM_KEY, "1");
  inTelegram = storageGet(sessionStorage, TELEGRAM_KEY) === "1";
  if (!inTelegram) return;
  document.documentElement.classList.add("tg");
  telegramPost("web_app_ready");
  telegramPost("web_app_expand");
  // A swipe down scrolls the terminal instead of closing the app.
  telegramPost("web_app_setup_swipe_behavior", { allow_vertical_swipe: false });
  telegramPost("web_app_set_header_color", { color: "#101114" });
  telegramPost("web_app_set_background_color", { color: "#101114" });
}

function scanAgain() {
  return inTelegram ? "Open Terax again from the Telegram bot, or scan the QR code in Terax." : "Open Phone access in Terax and scan the QR code again.";
}

function loadDevice() {
  try {
    const saved = JSON.parse(storageGet(localStorage, DEVICE_KEY) || "null");
    if (saved && /^[0-9a-f]{32}$/.test(saved.id) && /^[0-9a-f]{64}$/.test(saved.secret)) {
      // A device saved before handshake counters has none: it starts from 0.
      const counter = Number.isSafeInteger(saved.counter) && saved.counter > 0 ? saved.counter : 0;
      return { id: saved.id, secret: saved.secret, counter };
    }
  } catch {}
  return null;
}
// Agents a phone can mute alerts from, by icon key; "agent" stands for every other one.
const ALERT_AGENTS = ["claude", "codex", "cursor", "antigravity", "gemini", "opencode", "grok", "qwen", "copilot", "kimi", "pi", "agent"];

function loadAlerts(saved) {
  const value = saved && typeof saved === "object" ? saved : {};
  return {
    attention: value.attention !== false,
    finished: value.finished !== false,
    muted: Array.isArray(value.muted) ? value.muted.filter((agent) => ALERT_AGENTS.includes(agent)) : [],
  };
}

// The picture above the Agents lanes, picked from a dropdown and kept per phone. None shows the
// lanes alone and runs no animation. A stored choice that is no longer offered (Tiles, Flip discs)
// falls back to the orbit.
const HEROES = ["none", "orbit", "droplets", "atom"];

function loadPrefs() {
  const defaults = { fontSize: 0, wrap: false, view: "terminals", color: true, notify: false, keys: false, mode: "terminal", hero: "orbit", cards: true, alerts: loadAlerts(null), ...TeraxScreen.phonePrefs(null) };
  try {
    const saved = JSON.parse(storageGet(localStorage, PREFS_KEY) || "{}");
    return {
      fontSize: Number.isFinite(saved.fontSize) ? saved.fontSize : 0,
      wrap: saved.wrap === true,
      view: VIEWS.includes(saved.view) ? saved.view : "terminals",
      color: saved.color !== false,
      notify: saved.notify === true,
      keys: saved.keys === true,
      mode: saved.mode === "chat" ? "chat" : "terminal",
      hero: HEROES.includes(saved.hero) ? saved.hero : "orbit",
      cards: saved.cards !== false,
      alerts: loadAlerts(saved.alerts),
      ...TeraxScreen.phonePrefs(saved),
    };
  } catch {
    return defaults;
  }
}

const prefs = loadPrefs();

const state = {
  terminals: [],
  spaces: [],
  launchers: [],
  text: "",
  choices: null,
  // A terminal to show once the list has it: a new terminal, a session or a notification.
  wantLeaf: null,
  wantUntil: 0,
  leaf: null,
  spaceId: null,
  hash: null,
  // Columns the automatic font size fits: taken once per terminal, so resizing
  // the Mac window does not rescale the text on the phone.
  cols: 80,
  fitLeaf: null,
  liveCols: 80,
  stopped: false,
  stickToBottom: true,
  // Lines of history asked for: more once the reader reaches the top (`TeraxScreen.deeperLines`).
  depth: SCREEN_LINES,
  // The deeper screen asked for has not arrived yet; it keeps the reader's place when it does.
  deepening: false,
  // A full-screen program keeps no scrollback: "report" (wheel notches) or "arrows" (lines) when
  // the phone scrolls it, null when the phone scrolls the text it has.
  scroll: null,
  // The shown terminal waits at a block prompt: typing there goes as a whole line (`typingLive`).
  blockPrompt: false,
  mac: null,
  macBusy: false,
  restPending: null,
  macOff: false,
  // The Agents view: the lane on screen (null picks one), the dashboard part of the watch, ended
  // agents dismissed on this page. `sentPrompt`: per terminal, the menu last answered from either
  // view, while its keys go out and when the last one went.
  lane: null,
  dash: null,
  dismissed: new Set(),
  sentPrompt: new Map(),
  // The planet or project picked on the orbit, and finished agents checked on this page.
  focus: null,
  project: null,
  checked: new Set(),
  idleOpen: false,
  // Panes whose finished agent was checked here and the Mac has not been told yet.
  seenLeaves: new Set(),
  refreshing: false,
  refreshedAt: 0,
  // MenuTools' Wake-me-when-done alarm, rung here while the page is open.
  ringer: null,
  // What this page already has from Terax, by version; a watch asks only for what changed.
  versions: { screen: null, list: null, chat: null, decisions: null, dash: null },
  // The visible lines in their real colours: `lines[i]` styles text line `from + i`.
  styled: null,
  chat: null,
  decisions: [],
  answering: null,
  // "ok", "reconnecting", "down", "offline", or why Terax said goodbye: "sleep", "closed", "off".
  // "new" until Terax first answers.
  link: "new",
  linkSince: 0,
  failures: 0,
};

class ApiError extends Error {
  constructor(status, message, unpaired = false, code = null) {
    super(message);
    this.status = status;
    this.unpaired = unpaired;
    this.code = code;
  }
}

// Requests that change something on the Mac carry a random id, so one retried after a timeout runs
// once: Terax answers a repeat of a running id with "Still sending" and a finished one with its result.
const DEDUPED_METHODS = ["send", "key", "scroll", "open", "close", "decide", "mac.action"];

// Fresh request ids this tab has made. A retry may reuse an id only while Terax is sure to remember
// it, which `TeraxScreen.retryIdUsable` reads from this count and the id's age.
let idsSent = 0;

function newRequestId() {
  idsSent += 1;
  return TeraxCrypto.hex(crypto.getRandomValues(new Uint8Array(16)));
}

// Alerts Terax offers in its replies while this phone seems to look at the page. They light a dot on
// the Agents tab, never a banner. One the user can see a moment while the page is visible (the
// Agents view, or its own terminal, on screen) is proved by its id (`pa`), and Terax skips the push
// only for that alert. Any other alert is pushed after a short grace.
const inbox = TeraxScreen.alertInbox();
const proof = TeraxScreen.alertProof();
const SHOWN_DWELL_MS = 700;

function pageVisible() {
  return document.visibilityState === "visible";
}

function takeAlerts(list) {
  if (inbox.take(list).length === 0) return;
  renderAlerts();
  proveAlerts();
}

/** Whether what this alert is about can be seen now: the Agents view or its terminal, no sheet over it. */
function alertSeen(id) {
  const alert = inbox.shown().find((item) => item.id === id);
  const covered = document.querySelector(".sheet:not([hidden])") !== null;
  const watching = prefs.view === "sessions" || (prefs.view === "terminals" && alert !== undefined && alert.leaf === state.leaf);
  return TeraxScreen.alertOnScreen(inbox.showing(id), !watching, covered);
}

/** Starts the dwell for every alert that can be seen and is not proved yet; a proved one is done with. */
function proveAlerts() {
  if (!pageVisible()) return;
  for (const alert of inbox.shown()) {
    const ticket = alertSeen(alert.id) ? proof.shown(alert.id, true) : null;
    if (!ticket) continue;
    requestAnimationFrame(() => {
      setTimeout(() => {
        // The next watch carries the proof; replacing the open one sends it now.
        if (!proof.settle(ticket, pageVisible(), alertSeen(alert.id), Date.now())) return;
        inbox.dismiss(alert.id);
        renderAlerts();
        kick();
      }, SHOWN_DWELL_MS);
    });
  }
}

// A sheet opened over the view stops the alerts' dwell; closing it starts it again.
const sheetWatch = new MutationObserver(() => {
  if (document.querySelector(".sheet:not([hidden])")) proof.hidden();
  else proveAlerts();
});
for (const sheet of document.querySelectorAll(".sheet")) sheetWatch.observe(sheet, { attributes: true, attributeFilter: ["hidden"] });

/** The dot on the Agents tab: orange while an alert asks for the user, blue for a finish; none on that view. */
function renderAlerts() {
  const shown = inbox.shown();
  els.sessionsNews.hidden = shown.length === 0 || prefs.view === "sessions";
  els.sessionsNews.classList.toggle("asking", shown.some((alert) => alert.kind !== "finished"));
}

// Terax holds no push subscription for this phone (its push service dropped it, or the phone
// turned alerts on in another tab): a page with alerts on hands one over again, at most once a
// minute, without waiting for a reload.
const RENEW_GAP_MS = 60000;
let renewedAt = 0;

function renewNotifications() {
  // Another tab may have turned alerts off since this one loaded.
  const stored = storageGet(localStorage, PREFS_KEY);
  if (stored !== null) prefs.notify = TeraxScreen.storedNotify(stored);
  if (!TeraxScreen.renewDue(prefs.notify, notifyPending, renewedAt, Date.now(), RENEW_GAP_MS)) return;
  renewedAt = Date.now();
  void resumeNotifications().then(renderNotifyButton);
}

// The session requests go out on, once open.
let liveSession = null;
// An `away` sealed ahead under the counter after the newest request, so a page going to the
// background sends it at once: a browser may suspend the page before any await would return.
let preparedAway = null;

async function prepareAway(session) {
  const counter = session.reserve();
  const sealed = await session.sealAt(counter, { m: "away", p: {} });
  if (!preparedAway || preparedAway.session !== session || preparedAway.counter < counter) {
    preparedAway = { session, ...sealed };
  }
}

function beacon(session, body) {
  fetch("/api/rpc", {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream", "X-Terax-Session": session.id },
    body,
    cache: "no-store",
    keepalive: true,
  }).catch(() => {});
}

/**
 * The page went to the background: it stops proving anything, and tells Terax so alerts come by
 * push meanwhile. A request sealed after the prepared `away` would make it look older to Terax,
 * so then a fresh one follows. If neither arrives the phone still gets its alert after the grace,
 * since a hidden page never proves it saw one.
 */
function goneAway() {
  proof.hidden();
  const session = liveSession;
  const ready = preparedAway;
  preparedAway = null;
  if (!session || state.link !== "ok") return;
  const fresh = ready && ready.session === session;
  if (fresh) beacon(session, ready.body);
  if (!fresh || session.last() > ready.counter) {
    session
      .seal({ m: "away", p: {} })
      .then(({ body }) => beacon(session, body))
      .catch(() => {});
  }
  void prepareAway(session).catch(() => {});
}

async function post(path, headers, body, signal) {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream", ...headers },
    body,
    cache: "no-store",
    signal,
  });
  if (!response.ok) {
    const text = await response.text().catch(() => "");
    throw new ApiError(response.status, text || response.statusText);
  }
  return new Uint8Array(await response.arrayBuffer());
}

let device = null;
let sessionPromise = null;

/**
 * The next session handshake counter, saved before it is used so no handshake is ever sent twice
 * with one. Another tab of this page may have moved it on, so the stored value counts too.
 */
function nextHandshakeCounter() {
  const stored = loadDevice();
  const last = Math.max(device.counter || 0, stored && stored.id === device.id ? stored.counter : 0);
  device.counter = TeraxScreen.nextHandshakeCounter(last, Date.now());
  storageSet(localStorage, DEVICE_KEY, JSON.stringify(device));
  return device.counter;
}

function openSession() {
  return TeraxCrypto.openSession(device.id, TeraxCrypto.unhex(device.secret), nextHandshakeCounter(), (body) =>
    post("/api/session", { "X-Terax-Device": device.id }, body),
  );
}

function connect() {
  if (!sessionPromise) {
    const current = (async () => {
      let opened;
      try {
        try {
          opened = await openSession();
        } catch (error) {
          // 409: another tab used a higher counter meanwhile; the next one is above it.
          if (!(error instanceof ApiError && error.status === 409)) throw error;
          opened = await openSession();
        }
      } catch (error) {
        // Only Terax refusing the device itself means this phone is unpaired.
        if (error instanceof ApiError && error.status === 401) throw new ApiError(401, error.message, true);
        throw error;
      }
      // An epoch from an older session proves nothing to this one.
      proof.reset();
      preparedAway = null;
      const session = await TeraxCrypto.session(opened.id, opened.secret);
      liveSession = session;
      return session;
    })();
    sessionPromise = current;
    current.catch(() => {
      if (sessionPromise === current) sessionPromise = null;
    });
  }
  return sessionPromise;
}

// Every request and reply is sealed with the session key. A session Terax no
// longer knows is reopened once from the device secret. Any reply from Terax
// means the link works; failing to reach it says why when it can.
async function api(method, params, options = {}, retried = false) {
  if (!options.rid && DEDUPED_METHODS.includes(method)) options = { ...options, rid: newRequestId() };
  let reply;
  try {
    const current = connect();
    const session = await current;
    const message = { m: method, p: params ?? {} };
    if (options.rid) message.r = options.rid;
    const seen = proof.echo(pageVisible(), Date.now());
    if (seen !== null) message.pa = seen;
    const { counter, body } = await session.seal(message);
    void prepareAway(session).catch(() => {});
    let sealed;
    try {
      sealed = await post("/api/rpc", { "X-Terax-Session": session.id }, body, options.signal);
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        if (sessionPromise === current) sessionPromise = null;
        if (!retried) return api(method, params, options, true);
      }
      throw error;
    }
    reply = await session.open(counter, sealed);
  } catch (error) {
    // A request this page gave up on says nothing about the link.
    if (!aborted(error) && !options.signal?.aborted) linkTrouble(error);
    throw error;
  }
  takeAlerts(reply.alerts);
  if (reply.pg === true) renewNotifications();
  // Terax answered; a window that is gone or busy is still a problem with Terax.
  if (!reply.ok && (reply.status === 502 || reply.status === 504)) {
    linkTrouble(new ApiError(reply.status, reply.error || "Terax did not answer"));
  } else {
    linkOk();
  }
  if (!reply.ok) throw new ApiError(reply.status || 400, reply.error || "Request failed", false, typeof reply.code === "string" ? reply.code : null);
  return reply.result;
}

function aborted(error) {
  return error?.name === "AbortError";
}

let toastTimer = 0;
function toast(message, bad) {
  els.toast.textContent = message;
  els.toast.classList.toggle("bad", Boolean(bad));
  els.toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    els.toast.hidden = true;
  }, 2200);
}

// The link to Terax, shown by the dot in the pill and, when something is wrong, a banner that says
// what. Terax says goodbye before the Mac sleeps, Terax quits or phone access is turned off; that
// reason stays until Terax answers again, since a failed retry says nothing new.
const GOODBYES = ["sleep", "closed", "off"];

function linkOk() {
  if (state.link === "ok" && state.failures === 0) return;
  const back = state.link !== "new";
  state.link = "ok";
  state.failures = 0;
  renderLink();
  if (back) recheckHeldAnswers();
}

function linkTrouble(error) {
  if (error instanceof ApiError && error.status === 401) return;
  state.failures += 1;
  if (state.failures === 1 && !GOODBYES.includes(state.link)) state.linkSince = Date.now();
  if (!GOODBYES.includes(state.link)) {
    state.link = navigator.onLine === false ? "offline" : state.failures < 3 ? "reconnecting" : "down";
  }
  renderLink();
}

function sayGoodbye(reason) {
  state.link = GOODBYES.includes(reason) ? reason : "down";
  state.linkSince = Date.now();
  state.failures = 0;
  renderLink();
}

function linkText() {
  const at = new Date(state.linkSince || Date.now()).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  switch (state.link) {
    case "reconnecting":
      return ["Reconnecting\u2026", ""];
    case "offline":
      return ["This phone is offline", "Terax reconnects when the network is back."];
    case "sleep":
      return [`The Mac went to sleep at ${at}`, "Terax reconnects when it wakes."];
    case "closed":
      return [`Terax was closed at ${at}`, "It reconnects when Terax and phone access are back."];
    case "off":
      return ["Phone access was turned off in Terax", "Turn it on again on the Mac to reconnect."];
    default:
      return ["Can\u2019t reach Terax", "The Mac may be asleep or offline, or Terax closed. Retrying\u2026"];
  }
}

function renderLink() {
  const ok = state.link === "ok" || state.link === "new";
  els.linkDot.className = `dot ${state.link === "new" ? "" : ok ? "ok" : state.link === "reconnecting" ? "waiting" : "bad"}`;
  els.linkBanner.hidden = ok || state.stopped;
  // Answers cannot reach Terax while it is away; the card waits until it is back.
  document.body.classList.toggle("link-down", !ok && state.link !== "reconnecting");
  if (ok) return;
  const [title, detail] = linkText();
  els.linkTitle.textContent = title;
  els.linkDetail.textContent = detail;
  els.linkDetail.hidden = !detail;
}

function setLink(ok) {
  els.linkDot.className = `dot ${ok ? "ok" : "bad"}`;
}

function showEmpty(message) {
  els.empty.textContent = message;
  els.empty.hidden = false;
  els.screen.hidden = true;
}

function stop(message) {
  state.stopped = true;
  document.body.classList.add("stopped");
  syncClock();
  els.linkBanner.hidden = true;
  stopRinger();
  document.body.dataset.view = "terminals";
  for (const button of els.views) button.disabled = true;
  els.restToggle.hidden = true;
  setLink(false);
  showEmpty(message);
  els.input.disabled = true;
  for (const button of document.querySelectorAll("footer button")) button.disabled = true;
}

function handleError(error) {
  if (error instanceof ApiError && error.unpaired) {
    storageRemove(localStorage, DEVICE_KEY);
    stop(`This phone is no longer paired with Terax. ${scanAgain()}`);
  }
}

function preferredIn(terminals) {
  return (
    terminals.find((terminal) => terminal.agentStatus === "waiting") ||
    terminals.find((terminal) => terminal.active) ||
    terminals[0] ||
    null
  );
}

const VIEW_TITLES = { sessions: "Agents", mac: "This Mac" };

/** The pill names what is on screen and counts other terminals whose agent waits. */
function renderTabs() {
  const current = state.terminals.find((terminal) => terminal.leaf === state.leaf);
  els.pillTitle.textContent =
    prefs.view === "terminals" ? (current ? terminalName(current) : "Terminals") : VIEW_TITLES[prefs.view];
  const waiting = state.terminals.filter((terminal) => terminal.agentStatus === "waiting" && terminal.leaf !== state.leaf).length;
  els.waitingCount.hidden = waiting === 0;
  els.waitingCount.textContent = String(waiting);
  if (!els.switcher.hidden) renderSwitcher();
}

/** Every terminal by space, with close on each and a new one per space; split tabs as groups. */
function renderSwitcher() {
  const groups = new Map(state.spaces.map((space) => [space.id, { name: space.name, terminals: [] }]));
  for (const terminal of state.terminals) {
    const group = groups.get(terminal.spaceId) ?? { name: terminal.space, terminals: [] };
    group.terminals.push(terminal);
    groups.set(terminal.spaceId, group);
  }
  els.switcherList.replaceChildren(
    ...[...groups].map(([spaceId, group]) => {
      const section = el("section", "switcher-space");
      const head = el("div", "switcher-head");
      const add = el("button", "switcher-add");
      add.type = "button";
      add.setAttribute("aria-label", `New terminal in ${group.name}`);
      add.append(icon("plus"));
      add.addEventListener("click", () => {
        closeSwitcher();
        openNewSheet(spaceId, group.name);
      });
      head.append(el("span", "switcher-space-name", group.name), add);
      section.append(head);
      for (const entry of TeraxScreen.paneGroups(group.terminals)) {
        section.append(entry.group ? switcherTab(entry) : switcherRow(entry.terminal));
      }
      if (group.terminals.length === 0) section.append(el("p", "switcher-empty", "No terminals"));
      return section;
    }),
    legend(),
  );
}

/** A split tab: its title over one row per pane, each pane marked in a small map of the split. */
function switcherTab(entry) {
  const wrap = el("div", "switcher-group");
  wrap.setAttribute("role", "group");
  wrap.setAttribute("aria-label", `${entry.title}, ${entry.terminals.length} panes`);
  const head = el("div", "switcher-tab");
  head.append(paneMap(entry.boxes, -1), el("span", "label", entry.title));
  if (entry.terminals.some((terminal) => terminal.cold)) head.append(el("span", "switcher-note", "asleep"));
  const panes = el("div", "switcher-panes");
  entry.terminals.forEach((terminal, index) => {
    const name = terminal.agent || `Pane ${index + 1}`;
    panes.append(
      switcherRow(terminal, {
        name,
        spoken: `${terminalName(terminal)}, pane ${index + 1} of ${entry.terminals.length}`,
        map: paneMap(entry.boxes, index),
      }),
    );
  });
  wrap.append(head, panes);
  return wrap;
}

function switcherRow(terminal, pane = null) {
  const row = el("div", terminal.leaf === state.leaf ? "switcher-item selected" : "switcher-item");
  const pick = el("button", "switcher-pick");
  pick.type = "button";
  if (terminal.agentKey) {
    const badge = el("span", "s-mark");
    badge.append(mark(ICONS[terminal.agentKey] ? terminal.agentKey : "agent"), el("span", `s-dot dot ${terminal.agentStatus || ""}`));
    pick.append(badge);
  } else {
    pick.append(el("span", `dot ${terminal.agentStatus || ""}`));
  }
  pick.append(el("span", "label", pane ? pane.name : terminalName(terminal)));
  if (pane) {
    pick.setAttribute("aria-label", pane.spoken);
    pick.append(pane.map);
  } else if (terminal.cold) {
    pick.append(el("span", "switcher-note", "asleep"));
  }
  pick.addEventListener("click", () => {
    closeSwitcher();
    openLeaf(terminal.leaf);
  });
  const close = el("button", "switcher-x", "\u00d7");
  close.type = "button";
  close.setAttribute("aria-label", `Close ${terminalName(terminal)}`);
  close.addEventListener("click", () => {
    closeSwitcher();
    confirmClose(terminal);
  });
  row.append(pick, close);
  return row;
}

const PANE_MAP_SIZE = 20;

/** The tab's split drawn small, with pane `on` (an index, or -1 for none) in the accent colour. */
function paneMap(boxes, on) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${PANE_MAP_SIZE} ${PANE_MAP_SIZE}`);
  svg.setAttribute("class", "pane-map");
  svg.setAttribute("aria-hidden", "true");
  TeraxScreen.paneIcon(boxes, PANE_MAP_SIZE, 1).forEach((rect, index) => {
    const node = document.createElementNS(ns, "rect");
    // Inset half the 1 unit stroke, so outer strokes stay inside and neighbours keep a 1 unit gap.
    const w = Math.max(rect.w - 1, 0.5);
    const h = Math.max(rect.h - 1, 0.5);
    node.setAttribute("x", String(rect.x + 0.5));
    node.setAttribute("y", String(rect.y + 0.5));
    node.setAttribute("width", String(w));
    node.setAttribute("height", String(h));
    node.setAttribute("rx", String(Math.min(2, w / 3, h / 3)));
    if (index === on) node.setAttribute("class", "on");
    svg.append(node);
  });
  return svg;
}

function legend() {
  const node = el("p", "switcher-legend");
  for (const [kind, label] of [
    ["working", "Working"],
    ["waiting", "Needs you"],
    ["done", "Finished its turn"],
    ["", "No agent"],
  ]) {
    const item = el("span");
    item.append(el("span", `dot ${kind}`), label);
    node.append(item);
  }
  return node;
}

function openSwitcher() {
  els.switcher.classList.toggle("other-view", prefs.view !== "terminals");
  renderSwitcher();
  els.switcher.hidden = false;
  // Outside the terminal view the list is not kept fresh, so load it now.
  if (state.terminals.length === 0) void refreshList().then(renderSwitcher);
  els.switcherList.querySelector(".selected")?.scrollIntoView({ block: "nearest" });
}

function closeSwitcher() {
  els.switcher.hidden = true;
}

function terminalName(terminal) {
  if (!terminal.agent) return terminal.title;
  const agent = terminal.agent.toLowerCase();
  const title = terminal.title.toLowerCase();
  // A tab named after its agent ("Claude" running Claude Code) needs the name once.
  if (agent.includes(title) || title.includes(agent)) {
    return terminal.agent.length >= terminal.title.length ? terminal.agent : terminal.title;
  }
  return `${terminal.agent} \u00b7 ${terminal.title}`;
}

function confirmClose(terminal) {
  const running = terminal.agent ? `${terminal.agent} and anything else running in it stop.` : "Anything running in it stops.";
  openConfirm(`Close ${terminalName(terminal)}?`, `It closes on the Mac too. ${running}`, "Close terminal", () => void closeTerminal(terminal.leaf));
}

async function closeTerminal(leaf) {
  try {
    await queued(() => api("close", { leaf }));
    toast("Terminal closed");
    if (state.leaf === leaf) {
      state.leaf = null;
      state.hash = null;
    }
    await refreshList();
  } catch (error) {
    handleError(error);
    toast(error.message || "Could not close it", true);
  }
}

function selectLeaf(leaf) {
  if (state.leaf === leaf) return;
  const terminal = state.terminals.find((item) => item.leaf === leaf);
  state.leaf = leaf;
  state.spaceId = terminal ? terminal.spaceId : state.spaceId;
  state.hash = null;
  state.text = "";
  state.styled = null;
  state.scroll = null;
  state.chat = null;
  state.versions.screen = null;
  state.versions.chat = null;
  state.stickToBottom = true;
  state.depth = SCREEN_LINES;
  state.deepening = false;
  // Live text belongs to the terminal it was typed into; it stays there and the box starts afresh.
  if (typingLive()) {
    releaseTyper();
    els.input.value = "";
    autosize();
  }
  els.screen.textContent = "";
  els.chat.replaceChildren();
  renderChoices(null);
  renderUnsent();
  renderLiveTrouble();
  renderTabs();
  renderMode();
  renderDecision();
  kick();
}

/** Shows a terminal by its id, waiting for the list when it is new to the phone. */
function openLeaf(leaf) {
  if (!Number.isSafeInteger(leaf)) return;
  if (prefs.view !== "terminals") showView("terminals", false);
  if (state.terminals.some((terminal) => terminal.leaf === leaf)) {
    state.wantLeaf = null;
    selectLeaf(leaf);
    return;
  }
  // A new tab reaches the list after Terax renders it; give up after a few seconds.
  state.wantLeaf = leaf;
  state.wantUntil = Date.now() + 8000;
  kick();
}

/** The terminal list from a watch (or a one-off `list`), and what it means for the one shown. */
function applyList(result) {
  state.terminals = Array.isArray(result.terminals) ? result.terminals : [];
  // Text kept for a terminal that closed can never be sent.
  unsent = TeraxScreen.liveUnsent(unsent, state.terminals.map((terminal) => terminal.leaf));
  state.spaces = Array.isArray(result.spaces) ? result.spaces : [];
  state.launchers = Array.isArray(result.launchers) ? result.launchers : [];
  if (state.wantLeaf != null && Date.now() > state.wantUntil) state.wantLeaf = null;
  const wanted = state.terminals.find((terminal) => terminal.leaf === state.wantLeaf);
  if (wanted) {
    state.wantLeaf = null;
    state.leaf = null;
    selectLeaf(wanted.leaf);
    return;
  }
  const current = state.terminals.find((terminal) => terminal.leaf === state.leaf);
  if (current) {
    state.spaceId = current.spaceId;
  } else {
    // Through selectLeaf, so the gone terminal's text and answer buttons go with it.
    const preferred = preferredIn(state.terminals);
    state.leaf = null;
    if (preferred) {
      selectLeaf(preferred.leaf);
      return;
    }
    state.spaceId = null;
    state.hash = null;
    state.text = "";
    state.styled = null;
    els.screen.textContent = "";
    renderChoices(null);
    renderUnsent();
  }
  renderTabs();
  renderMode();
  renderDecision();
  if (state.leaf === null) showEmpty("No terminals are open in Terax.");
}

async function refreshList() {
  try {
    applyList(await api("list"));
  } catch (error) {
    handleError(error);
  }
}

const MIN_FONT = 5;
const MAX_FONT = 22;

function applyFont() {
  const width = els.wrap.clientWidth - 20;
  const fitted = width / (state.cols * 0.61);
  // Wrapped text needs no fitting to the Mac's width, only a size that reads well.
  const automatic = prefs.wrap || prefs.reflow ? Math.max(12, Math.min(14, fitted)) : Math.max(6, Math.min(14, fitted));
  const size = prefs.fontSize > 0 ? prefs.fontSize : automatic;
  els.screen.style.fontSize = `${size.toFixed(2)}px`;
  els.screen.classList.toggle("wrap", prefs.wrap && !prefs.reflow);
  els.screen.classList.toggle("reflow", prefs.reflow);
  els.screen.classList.toggle("color", prefs.color && !prefs.reflow);
  els.screen.classList.toggle("jb", prefs.termFont === "jetbrains");
  // Fit to phone width always wraps, so the Wrap button has nothing to change then.
  els.wrapToggle.setAttribute("aria-pressed", String(prefs.wrap));
  els.wrapToggle.hidden = prefs.reflow;
  els.fontLabel.textContent = prefs.fontSize > 0 ? `${size.toFixed(1)} px` : prefs.wrap || prefs.reflow ? "Automatic" : "Fits the width";
  if (state.text) fitScreenAnchor();
}

function currentFont() {
  return parseFloat(els.screen.style.fontSize) || 11;
}

function hex(color) {
  return `#${(color >>> 0).toString(16).padStart(6, "0").slice(-6)}`;
}

const STYLE_BOLD = 1;
const STYLE_ITALIC = 2;
const STYLE_UNDERLINE = 4;
const STYLE_STRIKE = 8;
const STYLE_FAINT = 16;

/** Text in one of the screen's styles; the terminal's default colours need no element. */
function styled(text, index) {
  const style = index >= 0 ? state.styled?.styles[index] : null;
  if (!Array.isArray(style)) return document.createTextNode(text);
  const [fg, bg, flags] = style;
  const colors = state.colors;
  if (colors && fg === colors.fg && bg === colors.bg && flags === 0) return document.createTextNode(text);
  const node = document.createElement("span");
  if (!colors || fg !== colors.fg) node.style.color = hex(fg);
  if (!colors || bg !== colors.bg) node.style.backgroundColor = hex(bg);
  if (flags & STYLE_BOLD) node.style.fontWeight = "700";
  if (flags & STYLE_ITALIC) node.style.fontStyle = "italic";
  const lines = [flags & STYLE_UNDERLINE ? "underline" : "", flags & STYLE_STRIKE ? "line-through" : ""].filter(Boolean);
  if (lines.length > 0) node.style.textDecoration = lines.join(" ");
  if (flags & STYLE_FAINT) node.style.opacity = "0.62";
  node.textContent = text;
  return node;
}

/** `lines[index].slice(start, end)` in the terminal's own colours when it has them. */
function pieces(lines, index, start, end) {
  const text = lines[index] ?? "";
  const shaded = prefs.color && state.styled && index >= state.styled.from ? state.styled.lines[index - state.styled.from] : null;
  if (!shaded) return [document.createTextNode(text.slice(start, end))];
  return TeraxScreen.slices(text, shaded, start, end).map(([piece, style]) => styled(piece, style));
}

/** The terminal area takes the Mac theme's own colours, so the program's colours read as there. */
function applyTerminalColors() {
  const colors = prefs.color ? state.colors : null;
  els.wrap.style.backgroundColor = colors ? hex(colors.bg) : "";
  els.wrap.style.color = colors ? hex(colors.fg) : "";
}

/** What a line looks like: its text and, on the Mac's visible rows, its colours. */
function lineKey(lines, index) {
  const text = lines[index] ?? "";
  const shaded = prefs.color && state.styled && index >= state.styled.from ? state.styled.lines[index - state.styled.from] : null;
  if (!Array.isArray(shaded) || shaded.length === 0) return text;
  const styles = state.styled.styles;
  let key = `${text}\u0001`;
  for (let at = 0; at + 1 < shaded.length; at += 2) key += `${shaded[at]}:${styles[shaded[at + 1]] ?? ""};`;
  return key;
}

// The screen's elements and what each one shows, so an update rebuilds only lines that changed.
const screenDom = { scope: "", keys: [], line: [] };

/**
 * One element per line, so the visible part can be found for copying. A new screen usually
 * differs from the last in a few lines (a spinner, a prompt) or by output scrolling up, so the
 * elements still showing the same thing stay and only the rest are built; rebuilding 400 lines
 * on every update made scrolling stutter while an agent worked.
 */
function renderScreenText(text) {
  const lines = text.split("\n");
  applyTerminalColors();
  const colors = state.colors;
  const scope = `${state.leaf}|${prefs.reflow ? "f" : prefs.wrap ? `w${state.liveCols}` : "p"}|${prefs.color}|${colors ? `${colors.fg},${colors.bg}` : ""}`;
  const items = [];
  if (prefs.reflow) {
    // Fit to phone width: plain text without borders or padding, wrapped by the page.
    const rows = TeraxScreen.reflowLines(lines);
    rows.forEach((row, index) => {
      const text = index === rows.length - 1 ? row.text : `${row.text}\n`;
      items.push({
        key: text,
        line: row.line,
        build: () => {
          const node = document.createElement("span");
          node.className = "ln";
          node.textContent = text;
          return node;
        },
      });
    });
  } else if (prefs.wrap) {
    const keys = lines.map((_, index) => lineKey(lines, index));
    for (const row of TeraxScreen.wrapRows(lines, TeraxScreen.lineKinds(lines), state.liveCols)) {
      const spans = row.lead ? [row.src.lead, ...row.src.body] : row.src.body;
      const first = spans.find((span) => span !== " ");
      items.push({
        key: `${row.rule ? "r" : row.lead ? "h" : ""}|${row.tail}|${spans.map((span) => (span === " " ? " " : `${keys[span[0]]}\u0002${span[1]},${span[2]}`)).join("\u0003")}`,
        line: first ? first[0] : 0,
        build: () => wrappedLine(row, lines),
      });
    }
  } else {
    lines.forEach((line, index) => {
      const last = index === lines.length - 1;
      items.push({
        key: `${lineKey(lines, index)}${last ? "" : "\n"}`,
        line: index,
        build: () => {
          const node = document.createElement("span");
          node.className = "ln";
          node.append(...pieces(lines, index, 0, line.length));
          if (!last) node.append("\n");
          return node;
        },
      });
    });
  }
  const keys = items.map((item) => item.key);
  if (scope !== screenDom.scope || screenDom.keys.length !== els.screen.children.length) {
    const fragment = document.createDocumentFragment();
    for (const item of items) fragment.append(item.build());
    els.screen.replaceChildren(fragment);
  } else {
    patchScreen(items, keys);
  }
  screenDom.scope = scope;
  screenDom.keys = keys;
  screenDom.line = items.map((item) => item.line);
  fitScreenAnchor();
}

/** Where the new lines line up with the old: how many old lines scrolled off the top. */
function screenShift(old, next) {
  if (next.length === 0) return 0;
  const probe = Math.min(4, next.length);
  for (let shift = 0; shift < old.length; shift += 1) {
    let same = true;
    for (let at = 0; at < probe && same; at += 1) same = old[shift + at] === next[at];
    if (same) return shift;
  }
  return 0;
}

function patchScreen(items, keys) {
  const screen = els.screen;
  const old = screenDom.keys;
  const shift = screenShift(old, keys);
  // Lines that scrolled off the top: while reading above the bottom, the text stays put.
  let lift = 0;
  if (shift > 0) {
    const nodes = screen.children;
    if (!state.stickToBottom && nodes[shift]) lift = nodes[shift].offsetTop - nodes[0].offsetTop;
    for (let n = 0; n < shift; n += 1) screen.firstElementChild?.remove();
  }
  const nodes = screen.children;
  items.forEach((item, index) => {
    const node = nodes[index];
    if (!node) screen.append(item.build());
    else if (old[index + shift] !== item.key) node.replaceWith(item.build());
  });
  while (screen.children.length > items.length) screen.lastElementChild?.remove();
  if (lift > 0) els.wrap.scrollTop = Math.max(0, els.wrap.scrollTop - lift);
}

/**
 * The Mac shows its screen from the top. After `clear` its old output sits in scrollback above
 * the prompt, so the phone keeps room under the screen for it to start at the top of its view
 * too; the old output is still there above, as it is on the Mac. Only a mostly empty screen
 * (more empty rows than lines) gets all that room: an empty row or two under a full screen gets
 * only their own height.
 */
function fitScreenAnchor() {
  const screen = els.screen;
  screen.style.paddingBottom = "";
  if (!state.styled?.blank || els.screen.hidden || state.scroll) return;
  const at = screenDom.line.findIndex((line) => line >= state.styled.from);
  const anchor = at >= 0 ? screen.children[at] : null;
  if (!anchor || at === 0) return;
  const style = getComputedStyle(screen);
  const base = Number.parseFloat(style.paddingBottom) || 0;
  const inset = Number.parseFloat(style.paddingTop) || 0;
  // Measured to the text's own end: the scroll-to-bottom button below it comes and goes.
  const fill = anchor.offsetTop - inset + els.wrap.clientHeight - (screen.offsetTop + screen.offsetHeight);
  const cleared = state.styled.blank > state.styled.lines.length;
  const room = cleared ? fill : Math.min(fill, state.styled.blank * currentFont() * 1.25);
  if (room > 0) screen.style.paddingBottom = `${Math.round(base + room)}px`;
}

function part(className, nodes) {
  const node = document.createElement("span");
  node.className = className;
  node.append(...nodes);
  return node;
}

function sourced(lines, spans) {
  return spans.flatMap((span) => (span === " " ? [document.createTextNode(" ")] : pieces(lines, span[0], span[1], span[2])));
}

/** The hidden tail keeps a box's edge and the line break in the text that copying reads. */
function wrappedLine(row, lines) {
  const node = document.createElement("span");
  node.className = `ln${row.rule ? " rule" : row.lead ? " hang" : ""}`;
  if (row.lead) node.append(part("lead", sourced(lines, [row.src.lead])), part("body", sourced(lines, row.src.body)));
  else node.append(...sourced(lines, row.src.body));
  const tail = document.createElement("span");
  tail.className = "tail";
  tail.textContent = `${row.tail}\n`;
  node.append(tail);
  return node;
}

let choicesKey = "";
// The terminal whose answer card was folded away. It stays folded, through answers, new questions
// and menus moved from the Mac, until the user opens it again by hand.
let choicesFolded = "";
// The terminal whose card the user opened again after it was folded, so landscape never folds it once more.
let choicesOpened = "";
function choicesFoldKey() {
  return String(state.leaf);
}
function typeHint() {
  return typingLive() ? "Type your answer below, then Enter" : "Type your answer below, then Send";
}

/**
 * The agent's menu as a card over the input: its question, then every option with its full
 * label and description, one under another (the list scrolls when it is long). Rebuilt only when
 * the menu changes, so a screen update never resets where the list was scrolled to.
 */
function renderChoices(found) {
  state.choices = found;
  if (!found) {
    choicesKey = "";
    els.choices.hidden = true;
    els.choices.replaceChildren();
    return;
  }
  const asked = state.text ? TeraxScreen.question(state.text) : "";
  const offer = menuOffer(state.leaf, TeraxScreen.menuKey(asked, found));
  const folded = choicesFolded === choicesFoldKey();
  const compact = prefs.answerStyle === "numbers";
  const key = JSON.stringify([asked, found.selected, found.options, offer, folded, compact]);
  if (key === choicesKey && !els.choices.hidden) return;
  // A tick or an answer in flight rebuilds the card; the same question keeps where the list was scrolled.
  const scrolled = !els.choices.hidden && els.choices.dataset.asked === asked ? (els.choices.querySelector(".choices-list")?.scrollTop ?? 0) : 0;
  choicesKey = key;
  const held = heldAnswer(state.leaf, TeraxScreen.menuKey(asked, found), offer, "choices-held");
  // The pointer rests on the free-text row, moved there from the phone or the Mac.
  const typing = found.options[found.selected]?.typed === true;
  els.choices.dataset.asked = asked;
  els.choices.classList.toggle("folded", folded);
  els.choices.classList.toggle("compact", compact);
  els.choices.hidden = false;
  if (folded) {
    const bar = el("button", "choices-bar");
    bar.type = "button";
    bar.setAttribute("aria-expanded", "false");
    bar.append(el("span", "choices-bar-text", asked || "The agent is asking"), el("span", "choices-bar-show", "Show"), chevronIcon("up"));
    bar.addEventListener("click", () => foldChoices(""));
    els.choices.replaceChildren(...[bar, typing ? el("span", "choices-typing", typeHint()) : null, held].filter(Boolean));
    return;
  }
  const head = el("div", "choices-head");
  const top = el("div", "choices-top");
  top.append(el("span", "choices-question", asked || "The agent is asking"));
  const hide = el("button", "choices-hide");
  hide.type = "button";
  hide.title = "Hide to see the whole terminal";
  hide.setAttribute("aria-label", "Hide the question");
  hide.setAttribute("aria-expanded", "true");
  hide.append(chevronIcon("down"));
  hide.addEventListener("click", () => foldChoices(choicesFoldKey()));
  top.append(hide);
  head.append(top);
  const many = found.options.some((option) => option.checked !== null);
  const digits = compact && !many && found.numbered === true;
  head.append(el("span", "choices-hint", many ? "Tap to tick, then Submit" : digits ? "Tap an option" : `${found.options.length} options`));
  if (typing) head.append(el("span", "choices-typing", typeHint()));
  if (held) head.append(held);
  const list = el("div", "choices-list");
  list.append(
    ...found.options.map((option, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "choice";
      if (index === found.selected) button.classList.add("selected");
      if (option.checked) button.classList.add("checked");
      if (option.checked !== null) button.setAttribute("aria-pressed", String(option.checked));
      const badge = el("span", "choice-number", option.checked ? "\u2713" : option.number === null ? "\u2192" : String(option.number));
      const text = el("span", "choice-text");
      text.append(el("span", "choice-label", option.typed ? "Type an answer" : option.label));
      if (option.detail) text.append(el("span", "choice-detail", option.detail));
      // Number buttons clamp both lines; the full text stays readable from the button's name.
      if (compact) button.title = option.detail ? `${option.label}: ${option.detail}` : option.label;
      button.append(badge, text);
      button.disabled = offer !== "open";
      button.addEventListener("click", () => void answer(index));
      return button;
    }),
  );
  els.choices.replaceChildren(head, list);
  list.scrollTop = scrolled;
}

function chevronIcon(direction) {
  const svg = icon("chevron");
  svg.classList.add("chevron", direction);
  return svg;
}

/** Folds the menu card into a bar over the input, or opens it again ("" opens). */
function foldChoices(fold) {
  // Opened by hand: the card stays open even where it leaves the terminal a sliver.
  if (!fold && choicesFolded) choicesOpened = choicesFolded;
  choicesFolded = fold;
  renderChoices(shownChoices());
  fitScreenAnchor();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
}

/** What a terminal's menu offers now: see `TeraxScreen.menuState`. */
function menuOffer(leaf, key) {
  return TeraxScreen.menuState(state.sentPrompt.get(leaf), key, Date.now(), MENU_RETRY_MS, idsSent);
}

/**
 * The line a menu shows while an answer to it failed: Retry resends that same answer under the
 * same request ids, so a key that did reach the terminal does not run again. A new answer waits
 * until the live screen shows the menu changed or gone.
 */
function heldAnswer(leaf, key, offer, className) {
  if (offer !== "retry" && offer !== "unconfirmed") return null;
  const guard = state.sentPrompt.get(leaf);
  const row = el("div", className);
  if (offer === "retry") {
    row.append(el("span", "held-text", "Your answer did not reach the terminal yet."));
    const retry = el("button", "held-retry", "Retry");
    retry.type = "button";
    retry.addEventListener("click", () => void answerMenu(leaf, key, [], guard));
    const discard = el("button", "held-retry", "Discard");
    discard.type = "button";
    discard.addEventListener("click", () => discardAnswer(leaf, guard));
    row.append(retry, discard);
  } else {
    const text = guard?.discarded
      ? "Answer discarded. Part of it may have reached the terminal; the menu comes back once the terminal shows where it stands."
      : "Terax could not confirm your answer. Check the terminal; the menu comes back once it shows the result.";
    row.append(el("span", "held-text", text));
    const check = el("button", "held-retry", "Check again");
    check.type = "button";
    check.addEventListener("click", () => void checkAgain(leaf));
    row.append(check);
  }
  return row;
}

/** Reads the terminal's live screen now for a held answer, and says what it found. */
async function checkAgain(leaf) {
  const outcome = await recheckAnswer(leaf);
  if (outcome === "held") toast("The terminal still shows this menu. Its buttons come back in a few seconds.");
  else if (outcome === "unknown") toast("Could not read the terminal; Terax tries again shortly.", true);
}

/** Gives up a failed answer; a fresh screen of the terminal says when its menu may be answered again. */
function discardAnswer(leaf, guard) {
  if (!TeraxScreen.discardAnswer(state.sentPrompt, leaf, guard)) return;
  refreshMenus();
  void recheckAnswer(leaf);
}

/**
 * The menu card for the terminal on screen, none while a permission request holds it or the
 * Question cards setting is off. An answer's keys only disable its buttons: hiding it made a
 * multi-select vanish and return on every tick.
 */
function shownChoices() {
  if (!prefs.cards || !state.text || state.decisions.some((item) => item.leaf === state.leaf)) return null;
  return TeraxScreen.choices(state.text);
}

/** Shows the menus again where an answer stopped holding them. */
function refreshMenus() {
  renderAgents();
  if (!state.text) return;
  renderChoices(shownChoices());
  fitScreenAnchor();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
}

// A key that got no answer has settled on the Mac by then; a fresh screen then says what happened.
const ANSWER_RECHECK_MS = 91000;
const ANSWER_SETTLE_MS = 90000;

/**
 * One answer to a terminal's menu, from either view; a second waits until this one has settled.
 * An answer that failed is held with its keys and request ids; answering that menu again retries it.
 */
async function answerMenu(leaf, key, keys, retryOf) {
  const pending = TeraxScreen.answerMenu(state.sentPrompt, leaf, key, keys, {
    send: (name, rid) => queued(() => sendNow("key", { key: name }, leaf, rid)),
    now: Date.now,
    retryMs: MENU_RETRY_MS,
    newId: newRequestId,
    idsSent: () => idsSent,
    retryOf,
  });
  refreshMenus();
  const result = await pending;
  if (result === "sent") setTimeout(refreshMenus, MENU_RETRY_MS + 100);
  else if (result === "failed") {
    refreshMenus();
    scheduleRecheck(leaf, ANSWER_RECHECK_MS, 0);
  }
  return result;
}

// One pending recheck per terminal with a held answer.
const recheckTimers = new Map();

function scheduleRecheck(leaf, delay, tries) {
  clearTimeout(recheckTimers.get(leaf));
  recheckTimers.set(
    leaf,
    setTimeout(() => {
      recheckTimers.delete(leaf);
      void recheckAnswer(leaf, tries);
    }, delay),
  );
}

/** The link works again: held answers waiting on an unreadable screen look at once. */
function recheckHeldAnswers() {
  for (const [leaf, guard] of state.sentPrompt) {
    if (guard.failed && recheckTimers.has(leaf)) void recheckAnswer(leaf);
  }
}

/**
 * A failed answer asks the terminal's own live screen, read for it now whatever view is shown
 * (never the Agents view's data, which can be older), whether its menu changed or went, by the
 * same rules as the terminal view. A terminal that is gone frees it. A screen it cannot read is
 * asked again with backoff for as long as the page is open (`recheckDelay`); one that still shows
 * the menu is asked again once the answer's keys have surely settled. "released", "held" or
 * "unknown".
 */
async function recheckAnswer(leaf, tries = 0) {
  const guard = state.sentPrompt.get(leaf);
  if (!guard?.failed) return "released";
  clearTimeout(recheckTimers.get(leaf));
  recheckTimers.delete(leaf);
  let text = null;
  try {
    const screen = await api("screen", { leaf, lines: SCREEN_LINES });
    text = typeof screen?.text === "string" ? screen.text : null;
  } catch (error) {
    if (error instanceof ApiError && error.status === 400 && /terminal/i.test(error.message)) text = "";
  }
  if (state.sentPrompt.get(leaf) !== guard) return "released";
  if (text === null) {
    if (!recheckTimers.has(leaf)) scheduleRecheck(leaf, TeraxScreen.recheckDelay(tries), tries + 1);
    return "unknown";
  }
  const now = Date.now();
  if (TeraxScreen.guardReleased(guard, TeraxScreen.menuKeyOf(text), now, idsSent)) {
    state.sentPrompt.delete(leaf);
    refreshMenus();
    return "released";
  }
  if (!guard.sending && guard.failed && !recheckTimers.has(leaf) && TeraxScreen.menuState(guard, guard.key, now, MENU_RETRY_MS, idsSent) === "unconfirmed") {
    scheduleRecheck(leaf, Math.max(0, guard.at + ANSWER_SETTLE_MS - now) + 1000, 0);
  }
  return "held";
}

/**
 * Moves the agent's selection with arrow keys and confirms, as a person would. The free-text row
 * only takes the pointer: the answer is typed in the input below and sent with Enter.
 */
async function answer(index) {
  const found = state.choices;
  const leaf = state.leaf;
  if (!found || leaf === null) return;
  const key = TeraxScreen.menuKey(TeraxScreen.question(state.text), found);
  if (menuOffer(leaf, key) !== "open") return;
  const typed = found.options[index].typed;
  // Focus inside the tap itself, or iOS will not open the keyboard. Any other answer needs no
  // typing, so the keyboard goes away.
  if (typed) {
    els.input.placeholder = typeHint();
    els.input.focus();
  } else {
    els.input.blur();
  }
  await answerMenu(leaf, key, TeraxScreen.answerKeys(found, index, currentTerminal()?.agentKey));
}

// Agents whose conversation Terax can read (their hooks report a transcript).
const CHAT_AGENTS = ["claude", "codex"];

function currentTerminal() {
  return state.terminals.find((terminal) => terminal.leaf === state.leaf) ?? null;
}

function chatAvailable() {
  const terminal = currentTerminal();
  return Boolean(terminal && CHAT_AGENTS.includes(terminal.agentKey));
}

/** Terminal or chat: the chat needs an agent that shares its conversation. */
function renderMode() {
  const can = chatAvailable() && prefs.view === "terminals";
  const chat = can && prefs.mode === "chat";
  els.mode.hidden = !can;
  document.body.classList.toggle("has-mode", can);
  for (const button of els.mode.querySelectorAll("button")) {
    button.setAttribute("aria-pressed", String(button.dataset.mode === (chat ? "chat" : "terminal")));
  }
  document.body.classList.toggle("chat-mode", chat);
  els.chat.hidden = !chat;
  if (chat) {
    els.screen.hidden = true;
    els.empty.hidden = true;
    renderChat();
  } else if (state.leaf !== null && state.text) {
    els.screen.hidden = false;
    els.empty.hidden = true;
  }
}

function setMode(mode) {
  if (prefs.mode === mode) return;
  prefs.mode = mode;
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  state.stickToBottom = true;
  renderMode();
  if (mode === "terminal" && state.text) {
    renderScreenText(state.text);
    renderChoices(shownChoices());
    els.wrap.scrollTop = els.wrap.scrollHeight;
  }
  kick();
}

function link(text, href) {
  if (!/^https?:\/\//i.test(href)) return document.createTextNode(text);
  const node = el("a", null, text);
  node.href = href;
  node.target = "_blank";
  node.rel = "noopener noreferrer";
  return node;
}

function inlineNodes(pieces) {
  return pieces.map((piece) => {
    if (piece.t === "code") return el("code", null, piece.v);
    if (piece.t === "bold") return el("strong", null, piece.v);
    if (piece.t === "italic") return el("em", null, piece.v);
    if (piece.t === "link") return link(piece.v, piece.href);
    return document.createTextNode(piece.v);
  });
}

/** A "Show more" fold: the box shows its first lines until the button opens it. */
function foldable(box, label) {
  const wrap = el("div", "c-fold");
  box.classList.add("c-folded");
  const more = el("button", "c-more", label);
  more.type = "button";
  more.addEventListener("click", () => {
    const open = box.classList.toggle("c-folded");
    more.textContent = open ? label : "Show less";
  });
  wrap.append(box, more);
  return wrap;
}

function copyButton(text, what) {
  const button = el("button", "c-copy", "Copy");
  button.type = "button";
  button.addEventListener("click", () => void copyText(text, what));
  return button;
}

/** A fenced block: its language and a copy button over text that scrolls sideways. */
function codeBlock(block) {
  const box = el("div", block.type === "table" ? "md-block md-table" : "md-block");
  const head = el("div", "md-block-head");
  head.append(el("span", "md-lang", block.type === "table" ? "table" : block.lang || "code"), copyButton(block.text, block.type === "table" ? "the table" : "the code"));
  const pre = el("pre", "md-code");
  pre.textContent = block.text;
  const lines = block.text.split("\n").length;
  box.append(head, TeraxChat.long(block.text, 16, 1e9) ? foldable(pre, `Show all ${lines} lines`) : pre);
  return box;
}

/** An agent's Markdown as elements; text never becomes markup. */
function markdown(text) {
  const fragment = document.createDocumentFragment();
  for (const block of TeraxChat.blocks(text)) {
    if (block.type === "code" || block.type === "table") {
      fragment.append(codeBlock(block));
    } else if (block.type === "heading") {
      const node = el("p", `md-h md-h${Math.min(block.level, 3)}`);
      node.append(...inlineNodes(block.inline));
      fragment.append(node);
    } else if (block.type === "list") {
      const list = el(block.ordered ? "ol" : "ul", "md-list");
      if (block.ordered && block.start !== 1) list.start = block.start;
      for (const item of block.items) {
        const li = el("li", item.depth > 0 ? `md-depth${item.depth}` : null);
        li.append(...inlineNodes(item.inline));
        list.append(li);
      }
      fragment.append(list);
    } else if (block.type === "quote") {
      const node = el("blockquote", "md-quote");
      node.append(...inlineNodes(block.inline));
      fragment.append(node);
    } else if (block.type === "rule") {
      fragment.append(el("hr", "md-rule"));
    } else {
      const node = el("p", "md-p");
      node.append(...inlineNodes(block.inline));
      fragment.append(node);
    }
  }
  return fragment;
}

/** One transcript line: a mark in the gutter, as the terminal draws it, and the content beside it. */
function chatRow(className, mark, ...content) {
  const row = el("div", `c-row ${className}`);
  const gutter = el("span", "c-mark", mark);
  gutter.setAttribute("aria-hidden", "true");
  const body = el("div", "c-body");
  body.append(...content);
  row.append(gutter, body);
  return row;
}

/** A prompt opens a turn: a rule with the time it was written, then the prompt. */
function userItem(item) {
  const turn = el("section", "c-turn");
  const rule = el("div", "c-rule");
  const time = TeraxChat.turnTime(item.at, new Date());
  if (time) rule.append(el("span", "c-time", time));
  const text = el("div", "c-user-text", item.text);
  turn.append(rule, chatRow("c-user", "\u203a", TeraxChat.long(item.text, 8, 700) ? foldable(text, "Show more") : text));
  return turn;
}

/**
 * A tool call as the terminal shows it: name and argument, then its first lines of output under an
 * elbow, each cut at the edge. Tapping the row shows all of it: prose wraps, other output scrolls
 * sideways so columns stay lined up.
 */
function toolItem(item) {
  const view = TeraxChat.toolView(item);
  const status = item.error ? "c-err" : typeof item.result === "string" ? "c-done" : "c-wait";
  const head = el("button", "c-tool-head");
  head.type = "button";
  head.append(el("span", "c-tool-name", view.name));
  if (view.arg) head.append(el("span", "c-tool-arg", view.arg));
  if (view.server) head.append(el("span", "c-tool-server", view.server));
  const row = chatRow(`c-tool ${status}${view.wrap ? " c-prose" : ""}`, "", head);
  if (view.lines === 0) {
    head.addEventListener("click", () => row.classList.toggle("open"));
    return row;
  }
  const out = el("div", "c-out");
  const elbow = el("span", "c-elbow", "\u23bf");
  elbow.setAttribute("aria-hidden", "true");
  const lines = el("div", "c-lines");
  for (const line of view.preview) lines.append(el("div", "c-line", line || "\u00a0"));
  out.append(elbow, lines);
  const label = view.preview.length === 0 ? `${view.lines} lines` : `\u2026 +${view.more} lines`;
  let more = null;
  if (view.more > 0) {
    more = el("button", "c-more c-more-tool", label);
    more.type = "button";
    out.append(more);
  }
  let full = null;
  const toggle = () => {
    const open = !row.classList.contains("open");
    row.classList.toggle("open", open);
    head.setAttribute("aria-expanded", String(open));
    if (view.more <= 0) return;
    if (open) {
      full ??= el("pre", "c-full", item.result.replace(/\s+$/, ""));
      lines.replaceWith(full);
    } else {
      full.replaceWith(lines);
    }
    more.textContent = open ? "Show less" : label;
  };
  head.setAttribute("aria-expanded", "false");
  head.addEventListener("click", toggle);
  more?.addEventListener("click", toggle);
  row.querySelector(".c-body").append(out);
  return row;
}

function chatItem(item) {
  if (item.role === "user") return userItem(item);
  if (item.role === "assistant") {
    const body = el("div", "c-md");
    body.append(markdown(item.text));
    return chatRow("c-assistant", "", body);
  }
  if (item.role === "tool") return toolItem(item);
  if (item.role === "command") return chatRow("c-command", "\u203a", el("span", "c-command-text", item.text));
  return chatRow("c-notice", "\u23bf", el("span", null, item.text));
}

// The chat keeps one element per transcript item while the item is unchanged, so an update
// rebuilds only what changed: a selection, an open tool row or a fold above it survives.
const chatView = { list: null, note: null, empty: null, keys: [], nodes: [] };

/** The chat's font and size, from this phone's settings. */
function applyChatType() {
  const type = TeraxChat.chatType(prefs.chatFont, prefs.chatSize);
  els.chat.dataset.font = prefs.chatFont;
  els.chat.style.setProperty("--chat-size", `${type.size}px`);
  els.chat.style.setProperty("--chat-code", `${type.code}px`);
  els.chat.style.setProperty("--chat-line", String(type.line));
}

function chatMessage(...lines) {
  chatView.list = null;
  const note = el("div", "chat-empty");
  note.append(...lines);
  els.chat.replaceChildren(note);
}

/** The first item at least partly on screen and where it sits, to keep it there across an update. */
function chatAnchor() {
  const top = els.wrap.getBoundingClientRect().top;
  const node = chatView.nodes.find((item) => item.getBoundingClientRect().bottom > top);
  return node ? { node, y: node.getBoundingClientRect().top } : null;
}

function renderChat() {
  if (els.chat.hidden) return;
  applyChatType();
  const chat = state.chat;
  if (!chat) {
    chatMessage(el("p", null, "Loading the conversation\u2026"));
    return;
  }
  if (chat.available !== true) {
    const back = el("button", null, "Show the terminal");
    back.type = "button";
    back.addEventListener("click", () => setMode("terminal"));
    chatMessage(
      el("p", null, "No conversation to show yet."),
      el("p", "chat-sub", "It appears after the agent's next message."),
      back,
    );
    return;
  }
  if (!chatView.list || !chatView.list.isConnected) {
    chatView.list = el("div", "chat-list");
    chatView.note = el("p", "chat-note", "Earlier messages are not shown");
    chatView.empty = el("p", "chat-empty", "No messages yet.");
    chatView.keys = [];
    chatView.nodes = [];
    els.chat.replaceChildren(chatView.note, chatView.list, chatView.empty);
  }
  const items = Array.isArray(chat.items) ? chat.items.filter((item) => item && typeof item === "object") : [];
  const keys = items.map(TeraxChat.itemKey);
  const anchor = state.stickToBottom ? null : chatAnchor();
  const { drop, keep } = TeraxChat.reuse(chatView.keys, keys);
  for (const node of chatView.nodes.slice(0, drop)) node.remove();
  for (const node of chatView.nodes.slice(drop + keep)) node.remove();
  const fresh = items.slice(keep).map(chatItem);
  chatView.list.append(...fresh);
  chatView.nodes = chatView.nodes.slice(drop, drop + keep).concat(fresh);
  chatView.keys = keys;
  chatView.note.hidden = !chat.truncated;
  chatView.empty.hidden = items.length > 0;
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
  else if (anchor?.node.isConnected) els.wrap.scrollTop += anchor.node.getBoundingClientRect().top - anchor.y;
}

/** The open permission request of the terminal on screen, answered with real decisions. */
function renderDecision() {
  const decision = state.leaf === null ? null : state.decisions.find((item) => item.leaf === state.leaf) ?? null;
  els.decision.hidden = !decision || prefs.view !== "terminals";
  if (!decision) {
    els.decision.replaceChildren();
    if (state.text) renderChoices(shownChoices());
    return;
  }
  renderChoices(null);
  const busy = state.answering === decision.id;
  const head = el("div", "decision-head");
  head.append(mark(decision.agent), el("span", "decision-title", `${AGENT_NAMES[decision.agent] ?? "The agent"} wants to use ${decision.tool}`));
  const preview = el("pre", "decision-preview");
  preview.textContent = decision.preview || decision.tool;
  const actions = el("div", "decision-actions");
  const button = (label, className, answer) => {
    const node = el("button", className, label);
    node.type = "button";
    node.disabled = busy;
    node.addEventListener("click", () => {
      els.input.blur();
      void decide(decision, answer);
    });
    return node;
  };
  actions.append(button("Allow", "allow", { behavior: "allow" }));
  decision.suggestions.forEach((label, index) => actions.append(button(label, "always", { behavior: "allow", remember: index })));
  actions.append(button("Deny", "deny", { behavior: "deny" }));
  els.decision.replaceChildren(head, preview, actions);
}

async function decide(decision, answer) {
  if (state.answering) return;
  state.answering = decision.id;
  renderDecision();
  try {
    await api("decide", { leaf: decision.leaf, request: decision.id, ...answer });
    state.decisions = state.decisions.filter((item) => item.id !== decision.id);
    toast(answer.behavior === "deny" ? "Denied" : "Allowed");
  } catch (error) {
    handleError(error);
    toast(error.message || "Could not answer", true);
    // The card stays and the next watch sends the whole list again: it drops a request answered
    // elsewhere and keeps one the hook still waits on.
    state.versions.decisions = null;
  } finally {
    state.answering = null;
    renderDecision();
    renderAgents();
    kick();
  }
}

function nearBottom() {
  const el = els.wrap;
  return el.scrollHeight - el.scrollTop - el.clientHeight < 48;
}

/**
 * The live screen of the terminal shown no longer has the menu an answer went to: an identical
 * question asked again shows at once instead of after MENU_RETRY_MS. Only a live screen may do
 * this; the Agents view's data can be older than the answer.
 */
function releaseAnsweredGuard(leaf, text) {
  const guard = state.sentPrompt.get(leaf);
  if (!guard) return;
  if (TeraxScreen.guardReleased(guard, TeraxScreen.menuKeyOf(text), Date.now(), idsSent)) state.sentPrompt.delete(leaf);
}

/** A screen from a watch: the text, and the visible lines in their real colours. */
function applyScreen(result) {
  if (result.gone) return;
  if (result.starting) {
    state.hash = null;
    showEmpty("Starting terminal");
    return;
  }
  state.hash = result.version;
  if (result.cols) {
    state.liveCols = result.cols;
    if (state.fitLeaf !== state.leaf) {
      state.fitLeaf = state.leaf;
      state.cols = result.cols;
      applyFont();
    }
  }
  state.text = typeof result.text === "string" ? result.text : "";
  releaseAnsweredGuard(state.leaf, state.text);
  state.styled =
    Array.isArray(result.lines) && Array.isArray(result.styles) && Number.isSafeInteger(result.from)
      ? { from: result.from, lines: result.lines, styles: result.styles, blank: Number.isSafeInteger(result.blank) ? Math.max(0, result.blank) : 0 }
      : null;
  state.colors = Number.isSafeInteger(result.fg) && Number.isSafeInteger(result.bg) ? { fg: result.fg, bg: result.bg } : null;
  state.scroll = result.scroll === "report" || result.scroll === "arrows" ? result.scroll : null;
  setBlockPrompt(result.prompt === true);
  if (prefs.mode === "terminal" || !chatAvailable()) {
    els.empty.hidden = true;
    els.screen.hidden = false;
  }
  // Older lines arriving above keep what the reader is looking at in place.
  const fromBottom = state.deepening && !state.stickToBottom ? els.wrap.scrollHeight - els.wrap.scrollTop : null;
  state.deepening = false;
  renderScreenText(state.text);
  renderChoices(shownChoices());
  // The answer buttons change the terminal's height.
  fitScreenAnchor();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
  else if (fromBottom !== null) els.wrap.scrollTop = Math.max(0, els.wrap.scrollHeight - fromBottom);
}

// Terax answers a watch as soon as anything this page shows changes (the terminal list, open
// permission requests, the screen or the chat of the terminal on screen), or after WATCH_WAIT_MS
// with nothing new; the page asks again at once. One watch is open at a time; switching what is
// shown replaces it, and Terax drops the replaced one.
const WATCHER = (() => {
  const bytes = crypto.getRandomValues(new Uint8Array(12));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
})();
let watchAbort = null;
let wakeWatch = null;

/** Starts the next watch now instead of when the open one is answered. */
function kick() {
  state.failures = Math.min(state.failures, 1);
  watchAbort?.abort();
  wakeWatch?.();
}

function pause(ms) {
  return new Promise((resolve) => {
    const timer = setTimeout(done, ms);
    function done() {
      clearTimeout(timer);
      if (wakeWatch === done) wakeWatch = null;
      resolve();
    }
    wakeWatch = done;
  });
}

function watchParams() {
  const terminals = prefs.view === "terminals";
  return {
    watcher: WATCHER,
    leaf: terminals ? state.leaf : null,
    lines: state.depth,
    view: terminals && prefs.mode === "chat" && chatAvailable() ? "chat" : "terminal",
    dash: prefs.view === "sessions",
    // Finished agents checked here, so the Mac stops showing them as done too.
    seen: [...state.seenLeaves],
    since: { ...state.versions },
    // A link in trouble checks back at once instead of waiting.
    wait: state.link === "ok" || state.link === "new" ? WATCH_WAIT_MS : 0,
  };
}

async function watchLoop() {
  while (!state.stopped) {
    if (document.hidden) {
      await pause(60000);
      continue;
    }
    const params = watchParams();
    const controller = new AbortController();
    watchAbort = controller;
    const limit = setTimeout(() => controller.abort(new DOMException("timeout", "TimeoutError")), params.wait + WATCH_SLACK_MS);
    try {
      const result = await api("watch", params, { signal: controller.signal });
      clearTimeout(limit);
      if (result?.farewell) {
        sayGoodbye(result.farewell);
        await pause(5000);
        continue;
      }
      for (const leaf of params.seen) state.seenLeaves.delete(leaf);
      // A new alert answered the watch; it came with the reply and shows as a banner.
      if (result?.nudge) continue;
      applyWatch(result, params);
    } catch (error) {
      clearTimeout(limit);
      if (state.stopped) return;
      handleError(error);
      // A replaced watch (abort without a timeout) starts again at once.
      const timedOut = controller.signal.reason?.name === "TimeoutError";
      if (controller.signal.aborted && !timedOut) continue;
      if (timedOut) linkTrouble(error);
      const goodbye = GOODBYES.includes(state.link);
      await pause(goodbye ? 10000 : RETRY_MS[Math.min(state.failures, RETRY_MS.length) - 1] ?? 1000);
    } finally {
      if (watchAbort === controller) watchAbort = null;
    }
  }
}

/** One watch answer; parts for a terminal that is no longer shown are dropped. */
function applyWatch(result, params) {
  if (!result || result.unchanged) return;
  if (result.list) {
    state.versions.list = result.list.version;
    applyList(result.list);
  }
  if (result.decisions) {
    state.versions.decisions = result.decisions.version;
    state.decisions = Array.isArray(result.decisions.items) ? result.decisions.items : [];
    renderTabs();
    renderDecision();
  }
  if (result.dash) {
    state.versions.dash = result.dash.version;
    state.dash = { agents: Array.isArray(result.dash.agents) ? result.dash.agents : [], ended: Array.isArray(result.dash.ended) ? result.dash.ended : [] };
  }
  if (result.list || result.decisions || result.dash) renderAgents();
  if (params.leaf === null || params.leaf !== state.leaf) return;
  if (result.screen) {
    state.versions.screen = result.screen.version;
    applyScreen(result.screen);
  }
  if (result.chat) {
    state.versions.chat = result.chat.version;
    state.chat = result.chat;
    renderChat();
  }
}

// Typed text and key presses go out one at a time, so they reach the
// terminal in the order they were tapped. Mac actions have their own lane, so
// a slow MenuTools never holds typing back.
function lane() {
  let tail = Promise.resolve();
  return (task) => {
    const run = tail.then(task);
    tail = run.catch(() => {});
    return run;
  };
}
const queued = lane();
const macQueued = lane();

/** The terminal is the one shown when the user tapped, even if they switch before it is sent. */
const SEND_TIMEOUT_MS = 15000;

function send(method, params, leaf = state.leaf) {
  return queued(async () => (await sendNow(method, params, leaf)).ok);
}

/** `{ ok }`, plus the refusal's `code` when Terax gave one. `rid` is reused for a retried send. */
async function sendNow(method, params, leaf, rid) {
  if (leaf === null) return { ok: false, code: null };
  // A stalled link must not hold the send queue (and an answer's guard) for minutes.
  const controller = new AbortController();
  const limit = setTimeout(() => controller.abort(new DOMException("timeout", "TimeoutError")), SEND_TIMEOUT_MS);
  try {
    await api(method, { leaf, ...params }, { signal: controller.signal, rid });
    if (leaf === state.leaf) state.stickToBottom = true;
    return { ok: true, code: null };
  } catch (error) {
    handleError(error);
    toast(aborted(error) || controller.signal.aborted ? "Could not send: no answer from Terax" : error.message || "Could not send", true);
    return { ok: false, code: error instanceof ApiError ? error.code : null };
  } finally {
    clearTimeout(limit);
  }
}

function savePrefs() {
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  applyFont();
}

function autosize() {
  els.input.style.height = "auto";
  els.input.style.height = `${Math.min(els.input.scrollHeight, 120)}px`;
}

// One send at a time: the text leaves the input at once, so a second tap cannot send it again.
// A send that was not confirmed is kept apart, above the input, with its own request id: Retry
// sends it again under that id, so if the first try did arrive Terax does not run it twice. It is
// never merged into what was typed since, which stays as it is.
let submitting = false;
let unsentSeq = 0;
// `{ id, text, leaf, rid, at, seq, code }`, oldest first.
let unsent = [];

function holdUnsent(text, leaf, rid, at, seq, code) {
  unsentSeq += 1;
  unsent.push({ id: unsentSeq, text, leaf, rid, at, seq, code });
  renderUnsent();
}

function dropUnsent(item) {
  unsent = unsent.filter((other) => other !== item);
  renderUnsent();
}

/** Sends `text` to `leaf` under `rid`; one that is not confirmed is held for Retry. */
async function sendText(text, leaf, rid, at, seq) {
  const result = await queued(() => sendNow("send", { text, enter: true }, leaf, rid));
  if (result.ok) return true;
  holdUnsent(text, leaf, rid, at, seq, result.code);
  return false;
}

function freshSend(text, leaf) {
  const rid = newRequestId();
  return sendText(text, leaf, rid, Date.now(), idsSent);
}

async function retryUnsent(item) {
  dropUnsent(item);
  if (TeraxScreen.unsentOffer(item, Date.now(), idsSent) === "retry") {
    await sendText(item.text, item.leaf, item.rid, item.at, item.seq);
  } else {
    await freshSend(item.text, item.leaf);
  }
}

/** The sends to the terminal on screen that were not confirmed, each with Retry and Discard. */
function renderUnsent() {
  const items = unsent.filter((item) => item.leaf === state.leaf);
  els.unsent.hidden = items.length === 0;
  els.unsent.replaceChildren(
    ...items.map((item) => {
      const offer = TeraxScreen.unsentOffer(item, Date.now(), idsSent);
      const row = el("div", "unsent-row");
      const label = offer === "retry" && !item.warned ? "Not confirmed" : "May have run";
      row.append(el("span", "unsent-label", label), el("span", "unsent-text", item.text));
      if (item.warned) {
        row.append(el("span", "unsent-warning", "It may already have run. Check the terminal; Edit again makes it a new send."));
      }
      const again = el("button", "unsent-action", offer === "retry" ? "Retry" : "Send again");
      again.type = "button";
      again.title = offer === "retry" ? "Sent once at most, even if the first try arrived" : "Check the terminal first: this is a new send";
      again.addEventListener("click", () => void retryUnsent(item));
      const edit = el("button", "unsent-action", item.warned ? "Edit anyway" : "Edit");
      edit.type = "button";
      edit.addEventListener("click", () => {
        if (els.input.value) {
          toast("Clear the input first", true);
          return;
        }
        if (TeraxScreen.unsentEdit(item, Date.now(), idsSent) === "warn") {
          renderUnsent();
          return;
        }
        dropUnsent(item);
        els.input.value = item.text;
        autosize();
        els.input.focus();
      });
      const discard = el("button", "unsent-action", "Discard");
      discard.type = "button";
      discard.addEventListener("click", () => dropUnsent(item));
      const actions = el("div", "unsent-actions");
      actions.append(again, edit, discard);
      row.append(actions);
      return row;
    }),
  );
}

// Live typing (on by default): the text box is mirrored into the terminal as it changes, so a
// shell's or an agent's suggestions show while typing. Enter and the keys go out after what was
// typed, and the box starts afresh. One request at a time, in order; text typed meanwhile rides
// the next one. A request Terax did not confirm stops it: the box is cleared and the page says so,
// since the terminal may hold any part of it.
let typer = null;
let typerLeaf = null;
// `{ leaf, text }`: live typing Terax did not confirm, shown above the input until dismissed.
let liveTrouble = null;

function currentTyper() {
  const leaf = state.leaf;
  if (leaf === null) return null;
  if (typer && typerLeaf === leaf && !typer.failed()) return typer;
  typer?.freeze();
  const own = TeraxScreen.liveTyper({
    send: (method, params, rid) => queued(() => sendNow(method, params, leaf, rid)),
    newId: newRequestId,
    failed: (lost) => typingFailed(own, leaf, lost),
  });
  typer = own;
  typerLeaf = leaf;
  return own;
}

/** What was typed so far still goes to its own terminal; the box starts empty for the next. */
function releaseTyper() {
  typer?.freeze();
  typer = null;
  typerLeaf = null;
}

function typingFailed(own, leaf, lost) {
  if (typer === own) {
    typer = null;
    typerLeaf = null;
    if (state.leaf === leaf) {
      els.input.value = "";
      autosize();
    }
  }
  liveTrouble = { leaf, text: lost.text };
  renderLiveTrouble();
}

function renderLiveTrouble() {
  const shown = liveTrouble && liveTrouble.leaf === state.leaf ? liveTrouble : null;
  els.liveNote.hidden = !shown;
  if (!shown) {
    els.liveNote.replaceChildren();
    return;
  }
  const row = el("div", "unsent-row live-row");
  row.append(el("span", "unsent-label", "Not confirmed"));
  if (shown.text) row.append(el("span", "unsent-text", shown.text));
  row.append(el("span", "unsent-warning", "Some typing may not have reached the terminal. Check it before you continue."));
  const dismiss = el("button", "unsent-action", "Dismiss");
  dismiss.type = "button";
  dismiss.addEventListener("click", () => {
    liveTrouble = null;
    renderLiveTrouble();
  });
  row.append(dismiss);
  els.liveNote.replaceChildren(row);
}

/**
 * The box as it is now goes to the terminal. Text with a line break (a pasted script) goes as one
 * paste without Enter, after what was typed before it, and the box starts afresh; a line break is
 * never typed as Enter and never joined into one line.
 */
function liveInput() {
  if (!typingLive()) return;
  const own = currentTyper();
  if (!own) return;
  if (/[\r\n]/.test(els.input.value)) {
    void own.paste(els.input.value);
    els.input.value = "";
    autosize();
    return;
  }
  own.input(els.input.value);
}

/** A key (Enter, an arrow, Backspace on an empty box): in live typing it follows what was typed. */
function pressKey(key) {
  if (!typingLive()) return send("key", { key });
  const own = currentTyper();
  if (!own) return Promise.resolve(false);
  own.input(els.input.value);
  const pressed = own.press(key);
  if (els.input.value) {
    els.input.value = "";
    autosize();
  }
  if (key === "enter") els.input.placeholder = LIVE_PLACEHOLDER;
  return pressed;
}

/**
 * Whether typing goes straight to the terminal now: live typing is on and the terminal is not at
 * a block prompt, whose line belongs to Terax's command editor and is sent whole, then submitted.
 */
function typingLive() {
  return prefs.liveTyping && !state.blockPrompt;
}

/** The terminal reached or left a block prompt: typing changes mode, and live text already typed stays there. */
function setBlockPrompt(prompt) {
  if (state.blockPrompt === prompt) return;
  const wasLive = typingLive();
  state.blockPrompt = prompt;
  if (wasLive && !typingLive()) {
    releaseTyper();
    if (els.input.value) {
      els.input.value = "";
      autosize();
    }
  }
  renderTyping();
  choicesKey = "";
}

/** The input says how typing goes: straight to the terminal, or type then Send. */
function renderTyping() {
  const live = typingLive();
  els.input.placeholder = live ? LIVE_PLACEHOLDER : CLASSIC_PLACEHOLDER;
  els.send.setAttribute("aria-label", live ? "Enter" : "Send");
  const glyph = el("span", "icon");
  glyph.append(icon(live ? "enter" : "send"));
  els.send.replaceChildren(glyph);
  els.form.classList.toggle("live", live);
  renderLiveTrouble();
}

els.form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (typingLive()) {
    void pressKey("enter");
    return;
  }
  if (submitting) return;
  submitting = true;
  const text = els.input.value;
  const leaf = state.leaf;
  els.input.value = "";
  autosize();
  try {
    if (await freshSend(text, leaf)) els.input.placeholder = CLASSIC_PLACEHOLDER;
  } finally {
    submitting = false;
  }
});

els.input.addEventListener("input", () => {
  autosize();
  liveInput();
});
els.input.addEventListener("compositionend", liveInput);
els.input.addEventListener("keydown", (event) => {
  // An empty box has nothing left to delete: Backspace goes to the terminal itself.
  if (typingLive() && event.key === "Backspace" && !event.isComposing && els.input.value === "") {
    event.preventDefault();
    void pressKey("backspace");
    return;
  }
  // Live typing has no line breaks in the box: Enter always goes to the terminal.
  if (event.key === "Enter" && (typingLive() || !event.shiftKey) && !event.isComposing) {
    event.preventDefault();
    els.form.requestSubmit();
  }
});

const REPEAT_DELAY_MS = 420;
const REPEAT_EVERY_MS = 70;

// Arrows and Backspace repeat while held, like a keyboard. A repeat waits for the one before it,
// so a slow link never leaves a backlog that keeps moving after the finger lifts.
for (const button of document.querySelectorAll("[data-key]")) {
  const key = button.dataset.key;
  let delay = null;
  let every = null;
  let repeated = false;
  let inFlight = false;
  const stop = () => {
    clearTimeout(delay);
    clearInterval(every);
    delay = every = null;
  };
  if (button.hasAttribute("data-repeat")) {
    button.addEventListener("pointerdown", () => {
      stop();
      repeated = false;
      delay = setTimeout(() => {
        every = setInterval(() => {
          if (inFlight) return;
          repeated = true;
          inFlight = true;
          void pressKey(key).finally(() => {
            inFlight = false;
          });
        }, REPEAT_EVERY_MS);
      }, REPEAT_DELAY_MS);
    });
    for (const type of ["pointerup", "pointercancel", "pointerleave"]) button.addEventListener(type, stop);
  }
  button.addEventListener("click", () => {
    if (repeated) {
      repeated = false;
      return;
    }
    void pressKey(key);
  });
}

$("font-down").addEventListener("click", () => {
  prefs.fontSize = Math.max(MIN_FONT, currentFont() - 1);
  savePrefs();
});
$("font-up").addEventListener("click", () => {
  prefs.fontSize = Math.min(MAX_FONT, currentFont() + 1);
  savePrefs();
});
$("font-fit").addEventListener("click", () => {
  prefs.fontSize = 0;
  state.cols = state.liveCols;
  savePrefs();
});

// A full-screen program (Claude Code's fullscreen view, vim, less) keeps its history itself, so
// past either end of the text the phone has, a swipe scrolls the program as the Mac's wheel does.
// It owns one viewport, so the Mac scrolls with it.
const programScroll = { y: null, t: null, v: 0, glide: 0, pending: 0, busy: false };
const MAX_SCROLL_STEPS = 10;
const LINES_PER_NOTCH = 3;

function scrollProgram(event) {
  const y = event.touches[0].clientY;
  const now = event.timeStamp;
  const dy = programScroll.y === null ? 0 : y - programScroll.y;
  const dt = programScroll.t === null ? 0 : now - programScroll.t;
  programScroll.y = y;
  programScroll.t = now;
  if (!state.scroll || state.leaf === null || dy === 0 || !els.chat.hidden) return;
  const wrap = els.wrap;
  const atTop = wrap.scrollTop <= 0;
  const atBottom = wrap.scrollHeight - wrap.scrollTop - wrap.clientHeight <= 1;
  if (!(dy > 0 ? atTop : atBottom)) return;
  const lines = -dy / (currentFont() * 1.25);
  // Lines a second, smoothed, so a flick keeps going after the finger lifts.
  if (dt > 0) programScroll.v = programScroll.v * 0.4 + ((lines * 1000) / dt) * 0.6;
  addProgramLines(lines);
}

function addProgramLines(lines) {
  const steps = state.scroll === "report" ? lines / LINES_PER_NOTCH : lines;
  if (Math.sign(steps) !== Math.sign(programScroll.pending)) programScroll.pending = 0;
  programScroll.pending = Math.max(-MAX_SCROLL_STEPS, Math.min(MAX_SCROLL_STEPS, programScroll.pending + steps));
  void flushProgramScroll();
}

/** A flick on a full-screen program keeps scrolling it, slowing down, as a native list would. */
function glideProgram() {
  cancelAnimationFrame(programScroll.glide);
  let last = performance.now();
  const step = (now) => {
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    programScroll.v *= Math.exp(-dt / 0.35);
    if (Math.abs(programScroll.v) < 4 || !state.scroll || state.leaf === null) {
      programScroll.glide = 0;
      programScroll.v = 0;
      return;
    }
    addProgramLines(programScroll.v * dt);
    programScroll.glide = requestAnimationFrame(step);
  };
  programScroll.glide = requestAnimationFrame(step);
}

/** One request at a time; steps that arrive meanwhile ride the next one. */
async function flushProgramScroll() {
  const steps = Math.trunc(programScroll.pending);
  if (programScroll.busy || steps === 0) return;
  programScroll.pending -= steps;
  programScroll.busy = true;
  const leaf = state.leaf;
  try {
    await api("scroll", { leaf, steps });
  } catch (error) {
    handleError(error);
    programScroll.pending = 0;
  } finally {
    programScroll.busy = false;
  }
  if (leaf === state.leaf) void flushProgramScroll();
  else programScroll.pending = 0;
}

// Two fingers on the terminal zoom its text; the page itself never zooms.
let pinch = null;
function fingerDistance(touches) {
  return Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
}
// Passive listeners: the browser scrolls the terminal without waiting for this page's script, so
// scrolling stays smooth while screens arrive. touch-action keeps pinches from zooming the page
// and overscroll-behavior keeps the edges from bouncing.
els.wrap.addEventListener(
  "touchstart",
  (event) => {
    // The chat has its own size setting; a pinch there would resize the hidden terminal.
    if (event.touches.length === 2 && els.chat.hidden) pinch = { distance: fingerDistance(event.touches) || 1, size: currentFont() };
    cancelAnimationFrame(programScroll.glide);
    programScroll.glide = 0;
    programScroll.v = 0;
    programScroll.y = event.touches.length === 1 ? event.touches[0].clientY : null;
    programScroll.t = event.touches.length === 1 ? event.timeStamp : null;
  },
  { passive: true },
);
els.wrap.addEventListener(
  "touchmove",
  (event) => {
    if (event.touches.length === 1) {
      scrollProgram(event);
      return;
    }
    if (!pinch || event.touches.length !== 2) return;
    const size = (pinch.size * fingerDistance(event.touches)) / pinch.distance;
    prefs.fontSize = Math.round(Math.min(MAX_FONT, Math.max(MIN_FONT, size)) * 2) / 2;
    applyFont();
  },
  { passive: true },
);
els.wrap.addEventListener(
  "touchend",
  (event) => {
    if (pinch && event.touches.length < 2) {
      pinch = null;
      savePrefs();
    }
    if (event.touches.length === 0 && Math.abs(programScroll.v) >= 12) glideProgram();
    else programScroll.v = 0;
  },
  { passive: true },
);
document.addEventListener("gesturestart", (event) => event.preventDefault());

function visibleText() {
  const top = els.wrap.scrollTop;
  const bottom = top + els.wrap.clientHeight;
  const lines = [...els.screen.children].filter((line) => line.offsetTop + line.offsetHeight > top && line.offsetTop < bottom);
  return lines.map((line) => line.textContent.replace(/\n$/, "")).join("\n");
}

async function copyText(text, what) {
  try {
    await navigator.clipboard.writeText(text.replace(/\s+$/, ""));
    toast(`Copied ${what}`);
  } catch {
    toast("This browser blocked copying", true);
  }
}

els.copy.addEventListener("click", () => {
  closeSwitcher();
  if (!state.text) {
    toast("Nothing to copy yet");
    return;
  }
  openSheet("Copy", [
    ["On screen", () => void copyText(visibleText(), "what is on screen")],
    ["Last 50 lines", () => void copyText(state.text.split("\n").slice(-50).join("\n"), "the last 50 lines")],
    ["Everything", () => void copyText(state.text, `${state.text.split("\n").length} lines`)],
  ]);
});

async function openTerminal(space, launcher, from = null) {
  try {
    const params = { space, launcher };
    if (from !== null) params.from = from;
    const result = await api("open", params);
    toast(launcher ? "Starting the agent" : "New terminal");
    openLeaf(result.leaf);
  } catch (error) {
    handleError(error);
    toast(error.message || "Could not open a terminal", true);
  }
}

/**
 * A shell or an agent launcher, started in the space's folder or in the folder of the terminal on
 * screen (Terax reads that terminal's folder itself; the phone names only the terminal).
 */
function openNewSheet(spaceId, spaceName) {
  const here = currentTerminal();
  openSheet(`New in ${spaceName}`, [
    ["Shell", () => void openTerminal(spaceId, null, here && prefs.openIn === "terminal" ? here.leaf : null)],
    ...state.launchers.map((launcher) => [
      launcher.label,
      () => void openTerminal(spaceId, launcher.id, here && prefs.openIn === "terminal" ? here.leaf : null),
    ]),
  ]);
  if (!here) return;
  const pick = el("div", "pick sheet-pick");
  pick.setAttribute("role", "radiogroup");
  pick.setAttribute("aria-label", "Start in");
  const options = [
    ["space", "Space folder"],
    ["terminal", "This terminal's folder"],
  ].map(([value, label]) => {
    const button = el("button", null, label);
    button.type = "button";
    button.setAttribute("role", "radio");
    button.addEventListener("click", () => {
      prefs.openIn = value;
      storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
      openNewSheet(spaceId, spaceName);
    });
    button.setAttribute("aria-checked", String(prefs.openIn === value));
    return button;
  });
  pick.append(...options);
  if (prefs.openIn !== "terminal") {
    els.sheetOptions.prepend(pick);
    return;
  }
  const note = el("p", "sheet-message sheet-pick-note", `Starts where ${terminalName(here)} is.`);
  els.sheetOptions.prepend(pick, note);
}

function renderKeys() {
  els.pad.hidden = !prefs.keys;
  els.pad.classList.toggle("arrow-pad", prefs.keysLayout === "pad");
  els.keysToggle.setAttribute("aria-pressed", String(prefs.keys));
}

els.keysToggle.addEventListener("click", () => {
  prefs.keys = !prefs.keys;
  // The keys stand in for the keyboard: opening them puts the phone keyboard away.
  if (prefs.keys) els.input.blur();
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderKeys();
});

// Send and the keys keep the text box focused, so the phone keyboard stays up between taps while
// typing. Answer buttons, permission buttons and the keys toggle let it go.
document.querySelector(".dock").addEventListener("pointerdown", (event) => {
  if (document.activeElement !== els.input) return;
  const button = event.target.closest("button");
  if (button && (button === els.send || els.pad.contains(button))) event.preventDefault();
});

els.paste.addEventListener("click", async () => {
  try {
    const text = await navigator.clipboard.readText();
    const { selectionStart, selectionEnd, value } = els.input;
    els.input.value = value.slice(0, selectionStart) + text + value.slice(selectionEnd);
    els.input.selectionStart = els.input.selectionEnd = selectionStart + text.length;
    autosize();
    liveInput();
  } catch {
    toast("Pasting was blocked. Long-press the text box instead.", true);
  }
});

els.switcherOpen.addEventListener("click", openSwitcher);
els.switcherClose.addEventListener("click", closeSwitcher);
els.switcher.addEventListener("click", (event) => {
  if (event.target === els.switcher) closeSwitcher();
});

// The page always matches the area above the on-screen keyboard, so focusing the text box never
// scrolls the page. Scrolling it made the box jump while the terminal redrew.
function fitViewport() {
  const viewport = window.visualViewport;
  const root = document.documentElement.style;
  root.setProperty("--app-height", `${Math.round(viewport ? viewport.height : window.innerHeight)}px`);
  root.setProperty("--app-top", `${Math.round(viewport ? viewport.offsetTop : 0)}px`);
  if (window.scrollX !== 0 || window.scrollY !== 0) window.scrollTo(0, 0);
  if (state.text) fitScreenAnchor();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
}
window.visualViewport?.addEventListener("resize", fitViewport);
window.visualViewport?.addEventListener("scroll", fitViewport);
fitViewport();

// Under this height the terminal is a sliver: the Terminal/Chat switch would cover the answer card's
// fold button, so it hides, and in landscape an open card folds itself.
const SHORT_TERMINAL_PX = 120;
// The terminal's height as last seen by its scroll and resize handlers.
let wrapHeight = els.wrap.clientHeight;
const phoneLandscape = window.matchMedia("(orientation: landscape) and (max-height: 520px)");
let shortCheck = 0;

function checkShortTerminal() {
  shortCheck = 0;
  const height = els.wrap.clientHeight;
  if (height === 0) return;
  const short = height < SHORT_TERMINAL_PX;
  document.body.classList.toggle("term-short", short);
  if (!short || !phoneLandscape.matches || els.choices.hidden) return;
  const terminal = choicesFoldKey();
  if (terminal !== choicesFolded && terminal !== choicesOpened) foldChoices(terminal);
}

if (typeof ResizeObserver === "function") {
  const dock = document.querySelector("footer.dock");
  // The dock grows when the keys, a held send or the answer card open: the terminal keeps its last
  // lines in view while it was at the bottom, and toasts stay above the dock.
  new ResizeObserver(() => {
    wrapHeight = els.wrap.clientHeight;
    if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
    // Folding changes the layout again, so it waits for the next frame.
    if (!shortCheck) shortCheck = requestAnimationFrame(checkShortTerminal);
  }).observe(els.wrap);
  new ResizeObserver(() => {
    if (dock.offsetHeight > 0) document.documentElement.style.setProperty("--dock-h", `${dock.offsetHeight}px`);
  }).observe(dock);
}
renderKeys();
renderTyping();
els.wrapToggle.addEventListener("click", () => {
  prefs.wrap = !prefs.wrap;
  savePrefs();
  if (state.text) renderScreenText(state.text);
});

function notifyHint() {
  return pushSupported()
    ? "When an agent needs input or finishes, even with this page closed"
    : /iPhone|iPad/.test(navigator.userAgent)
      ? "On iPhone, add this page to the Home Screen and open it from there"
      : "This browser cannot show notifications for this page";
}

const ANSWER_STYLE_SUBS = {
  cards: "Full text of every option",
  numbers: "One short line per option",
};
const KEYS_LAYOUT_SUBS = {
  strip: "Keys in two rows, one in landscape",
  pad: "Arrow keys laid out as on a keyboard",
};
const TERM_FONT_SUBS = {
  system: "The phone's own monospace",
  jetbrains: "The Mac terminal's font. Symbols it lacks come from the phone's",
};
const CHAT_FONT_SUBS = {
  terminal: "The terminal view's monospace",
  jetbrains: "The Mac terminal's font, loaded once when picked",
  system: "The phone's reading font",
  rounded: "The phone's rounded font, softer for long answers",
  serif: "A book face for long answers. Code stays monospace",
};

/** A two-way choice in the settings sheet: the picked button is checked. */
function renderPick(attribute, value) {
  for (const button of els.settings.querySelectorAll(`[${attribute}]`)) {
    button.setAttribute("aria-checked", String(button.getAttribute(attribute) === value));
  }
}

function renderSettings() {
  els.colorToggle.checked = prefs.color;
  els.colorToggle.disabled = prefs.reflow;
  els.reflowToggle.checked = prefs.reflow;
  els.cardsToggle.checked = prefs.cards;
  els.answerStyleRow.hidden = !prefs.cards;
  els.answerStyleSub.textContent = ANSWER_STYLE_SUBS[prefs.answerStyle];
  renderPick("data-answer-style", prefs.answerStyle);
  els.liveToggle.checked = prefs.liveTyping;
  els.keysLayoutSub.textContent = KEYS_LAYOUT_SUBS[prefs.keysLayout];
  renderPick("data-keys-layout", prefs.keysLayout);
  els.termFontSub.textContent = TERM_FONT_SUBS[prefs.termFont];
  renderPick("data-term-font", prefs.termFont);
  els.chatFontSub.textContent = CHAT_FONT_SUBS[prefs.chatFont];
  renderPick("data-chat-font", prefs.chatFont);
  renderPick("data-chat-size", prefs.chatSize);
  const type = TeraxChat.chatType(prefs.chatFont, prefs.chatSize);
  els.chatSample.dataset.font = prefs.chatFont;
  els.chatSample.style.setProperty("--chat-size", `${type.size}px`);
  els.chatSample.style.setProperty("--chat-code", `${type.code}px`);
  els.chatSample.style.setProperty("--chat-line", String(type.line));
  els.notifyToggle.checked = notifyWant ?? prefs.notify;
  els.notifyToggle.disabled = !pushSupported();
  els.notifySub.textContent = notifyHint();
  renderAlertPrefs();
  renderNotifyButton();
}

/** Which alerts this phone wants: needs-you and finished, and from which agents. */
function renderAlertPrefs() {
  els.alertPrefs.hidden = !prefs.notify;
  els.alertAttention.checked = prefs.alerts.attention;
  els.alertFinished.checked = prefs.alerts.finished;
  els.alertAgents.replaceChildren(
    ...ALERT_AGENTS.map((agent) => {
      const muted = prefs.alerts.muted.includes(agent);
      const chip = el("button", `agent-chip${muted ? " muted" : ""}`);
      chip.type = "button";
      chip.setAttribute("aria-pressed", String(!muted));
      chip.setAttribute("aria-label", `${AGENT_NAMES[agent]}: ${muted ? "muted" : "on"}`);
      chip.append(mark(agent), el("span", null, AGENT_NAMES[agent]));
      chip.addEventListener("click", () => {
        const next = new Set(prefs.alerts.muted);
        if (next.has(agent)) next.delete(agent);
        else next.add(agent);
        prefs.alerts.muted = ALERT_AGENTS.filter((name) => next.has(name));
        void saveAlertPrefs();
      });
      return chip;
    }),
  );
}

async function saveAlertPrefs() {
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderAlertPrefs();
  if (!prefs.notify) return;
  try {
    await api("push.prefs", prefs.alerts);
  } catch (error) {
    handleError(error);
    toast("Could not save this on the Mac; it is kept here and sent next time", true);
  }
}

els.alertAttention.addEventListener("change", () => {
  prefs.alerts.attention = els.alertAttention.checked;
  void saveAlertPrefs();
});
els.alertFinished.addEventListener("change", () => {
  prefs.alerts.finished = els.alertFinished.checked;
  void saveAlertPrefs();
});
for (const button of els.mode.querySelectorAll("button")) {
  button.addEventListener("click", () => setMode(button.dataset.mode === "chat" ? "chat" : "terminal"));
}

// The header bell, beside Rest: one tap turns alerts on or off. A browser without push keeps a
// dim bell whose tap says why. The bell and the settings switch share one change at a time; a
// choice made while one runs is applied after it, so the last choice wins.
let notifyPending = false;
let notifyWant = null;

async function requestNotifications(on) {
  notifyWant = on;
  if (notifyPending) return;
  notifyPending = true;
  renderSettings();
  try {
    for (let applied = null; notifyWant !== applied; ) {
      applied = notifyWant;
      await setNotifications(applied);
    }
  } finally {
    notifyWant = null;
    notifyPending = false;
    renderSettings();
  }
}

function renderNotifyButton() {
  const button = els.notifyButton;
  const supported = pushSupported();
  const on = supported && prefs.notify;
  button.setAttribute("aria-pressed", String(on));
  button.classList.toggle("unsupported", !supported);
  button.disabled = notifyPending;
  button.setAttribute(
    "aria-label",
    on ? "Notifications are on. Tap to turn them off." : supported ? "Notifications. Tap to get alerts with this page closed." : notifyHint(),
  );
  if (on || notifyPending) button.classList.remove("nudge");
  const slot = button.querySelector(".icon");
  const want = on ? "bell" : "bellOff";
  if (slot.dataset.icon !== want) {
    slot.dataset.icon = want;
    slot.replaceChildren(icon(want));
  }
}

// With alerts off the bell blinks when the page opens, and again when it comes back after a while,
// unless the browser cannot do push or the user blocked notifications (a tap could not fix either).
const NUDGE_GAP_MS = 10 * 60 * 1000;
let nudgedAt = 0;
function nudgeNotifyButton() {
  if (prefs.notify || notifyPending || !pushSupported() || Notification.permission === "denied") return;
  if (nudgedAt && Date.now() - nudgedAt < NUDGE_GAP_MS) return;
  nudgedAt = Date.now();
  const button = els.notifyButton;
  button.classList.remove("nudge");
  void button.offsetWidth;
  button.classList.add("nudge");
}
els.notifyButton.addEventListener("animationend", (event) => {
  if (event.target === els.notifyButton) els.notifyButton.classList.remove("nudge");
});

els.notifyButton.addEventListener("click", () => {
  if (notifyPending) return;
  if (!pushSupported()) {
    toast(notifyHint(), true);
    return;
  }
  void requestNotifications(!prefs.notify);
});

els.settingsOpen.addEventListener("click", () => {
  closeSwitcher();
  renderSettings();
  els.settings.hidden = false;
});
for (const button of [els.settingsClose, els.settingsX]) {
  button.addEventListener("click", () => {
    els.settings.hidden = true;
  });
}
els.settings.addEventListener("click", (event) => {
  if (event.target === els.settings) els.settings.hidden = true;
});
els.colorToggle.addEventListener("change", () => {
  prefs.color = els.colorToggle.checked;
  savePrefs();
  if (state.text) renderScreenText(state.text);
});
els.cardsToggle.addEventListener("change", () => {
  prefs.cards = els.cardsToggle.checked;
  savePrefs();
  renderSettings();
  if (!state.text) return;
  renderChoices(shownChoices());
  fitScreenAnchor();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
});
els.notifyToggle.addEventListener("change", () => void requestNotifications(els.notifyToggle.checked));
els.reflowToggle.addEventListener("change", () => {
  prefs.reflow = els.reflowToggle.checked;
  savePrefs();
  renderSettings();
  if (state.text) renderScreenText(state.text);
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
});
for (const button of els.settings.querySelectorAll("[data-answer-style]")) {
  button.addEventListener("click", () => {
    prefs.answerStyle = button.dataset.answerStyle === "numbers" ? "numbers" : "cards";
    savePrefs();
    renderSettings();
    if (!state.text) return;
    renderChoices(shownChoices());
    fitScreenAnchor();
    if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
  });
}
els.liveToggle.addEventListener("change", () => {
  const wasLive = typingLive();
  prefs.liveTyping = els.liveToggle.checked;
  savePrefs();
  // The note is about the live typing being switched; the terminal itself is the record now.
  liveTrouble = null;
  if (typingLive()) {
    // What the box holds was never sent; it is typed into the terminal now, without Enter.
    liveInput();
  } else if (wasLive) {
    // What the box holds is already in the terminal; sending it again would type it twice.
    releaseTyper();
    if (els.input.value) {
      els.input.value = "";
      autosize();
      toast("What you typed stays in the terminal");
    }
  }
  renderTyping();
  renderSettings();
  // The free-text hint names Enter or Send.
  choicesKey = "";
  if (state.text) renderChoices(shownChoices());
});
for (const button of els.settings.querySelectorAll("[data-keys-layout]")) {
  button.addEventListener("click", () => {
    prefs.keysLayout = button.dataset.keysLayout === "pad" ? "pad" : "strip";
    savePrefs();
    renderSettings();
    renderKeys();
  });
}
// Chat type changes keep the reader where they were, or at the bottom when they were there.
function chatTypeChanged() {
  savePrefs();
  renderSettings();
  if (els.chat.hidden) return;
  const anchor = state.stickToBottom ? null : chatAnchor();
  applyChatType();
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
  else if (anchor?.node.isConnected) els.wrap.scrollTop += anchor.node.getBoundingClientRect().top - anchor.y;
}
for (const button of els.settings.querySelectorAll("[data-chat-font]")) {
  button.addEventListener("click", () => {
    prefs.chatFont = TeraxScreen.phonePrefs({ chatFont: button.dataset.chatFont }).chatFont;
    chatTypeChanged();
  });
}
for (const button of els.settings.querySelectorAll("[data-chat-size]")) {
  button.addEventListener("click", () => {
    prefs.chatSize = TeraxScreen.phonePrefs({ chatSize: button.dataset.chatSize }).chatSize;
    chatTypeChanged();
  });
}
for (const button of els.settings.querySelectorAll("[data-term-font]")) {
  button.addEventListener("click", () => {
    prefs.termFont = button.dataset.termFont === "jetbrains" ? "jetbrains" : "system";
    savePrefs();
    renderSettings();
    applyFont();
    if (state.stickToBottom && els.chat.hidden) els.wrap.scrollTop = els.wrap.scrollHeight;
  });
}

// Notifications: the page subscribes through a service worker and hands Terax the subscription.
// Terax sends each alert encrypted for this browser, so the push service relays only ciphertext.
function pushSupported() {
  return window.isSecureContext && "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
}

function base64UrlBytes(text) {
  const padded = text.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (text.length % 4)) % 4);
  return Uint8Array.from(atob(padded), (char) => char.charCodeAt(0));
}

function sameBytes(buffer, bytes) {
  if (!buffer) return false;
  const view = new Uint8Array(buffer);
  return view.length === bytes.length && view.every((byte, index) => byte === bytes[index]);
}

// Terax makes a new signing key each time it starts, so an older subscription is replaced.
async function subscribePush() {
  const registration = await navigator.serviceWorker.register("/sw.js", { scope: "/" });
  await navigator.serviceWorker.ready;
  const { key } = await api("push.key");
  const applicationServerKey = base64UrlBytes(key);
  await TeraxScreen.handOverSubscription({
    current: async () => {
      const subscription = await registration.pushManager.getSubscription();
      if (subscription && sameBytes(subscription.options?.applicationServerKey, applicationServerKey)) return subscription;
      await subscription?.unsubscribe();
      return subscribeAgain(registration, applicationServerKey);
    },
    send: (subscription) => api("push.subscribe", { ...subscription.toJSON(), prefs: prefs.alerts }),
    // Its push service no longer knows it (Terax was told 404 or 410): a new one replaces it.
    drop: (subscription) => subscription.unsubscribe().catch(() => {}),
    fresh: () => subscribeAgain(registration, applicationServerKey),
  });
}

// The browser's push service can refuse a subscription made right after the previous one was
// dropped (Terax's key changes each run), so a refusal is tried once more after a pause.
async function subscribeAgain(registration, applicationServerKey) {
  const options = { userVisibleOnly: true, applicationServerKey };
  try {
    return await registration.pushManager.subscribe(options);
  } catch (error) {
    if (error?.name !== "AbortError") throw error;
    await (await registration.pushManager.getSubscription())?.unsubscribe();
    await new Promise((resolve) => setTimeout(resolve, 1500));
    return registration.pushManager.subscribe(options);
  }
}

/** What went wrong turning alerts on, in words a person can act on. */
function notifyError(error) {
  const message = String(error?.message || "");
  // Terax's own refusals (an ApiError) say what they mean; the browser's say only "push service error".
  if (!(error instanceof ApiError) && (error?.name === "AbortError" || /push service/i.test(message))) {
    return "This browser could not reach its push service. Check the phone's connection and try again; Chrome needs Google's push service, which some networks block.";
  }
  return message || "Could not change notifications";
}

async function setNotifications(on) {
  try {
    if (on) {
      if ((await Notification.requestPermission()) !== "granted") {
        toast("Notifications are blocked for this page", true);
        prefs.notify = false;
      } else {
        await subscribePush();
        prefs.notify = true;
        toast("Notifications are on");
      }
    } else {
      prefs.notify = false;
      await api("push.unsubscribe").catch(() => {});
      const registration = await navigator.serviceWorker.getRegistration("/");
      await (await registration?.pushManager.getSubscription())?.unsubscribe();
    }
  } catch (error) {
    prefs.notify = false;
    handleError(error);
    console.warn("[terax] notifications:", error);
    toast(notifyError(error), true);
  }
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderSettings();
}

/** Renews the subscription on each load, so Terax has it again after it restarted. */
const RENEW_TIMEOUT_MS = 20000;

async function resumeNotifications() {
  if (!prefs.notify || !pushSupported() || notifyPending) return;
  if (Notification.permission !== "granted") {
    prefs.notify = false;
    storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
    return;
  }
  notifyPending = true;
  renderSettings();
  try {
    // A worker that never gets ready must not keep the bell and switch locked.
    await Promise.race([
      subscribePush(),
      new Promise((_, reject) => setTimeout(() => reject(new Error("renewal timed out")), RENEW_TIMEOUT_MS)),
    ]);
  } catch (error) {
    console.warn("[terax] could not renew notifications:", error);
  } finally {
    notifyPending = false;
    renderSettings();
  }
  // The switch was used while the renewal ran.
  if (notifyWant !== null && notifyWant !== prefs.notify) void requestNotifications(notifyWant);
  else notifyWant = null;
}

navigator.serviceWorker?.addEventListener("message", (event) => {
  if (event.data?.type === "open-leaf") openLeaf(event.data.leaf);
  if (event.data?.type === "open-view" && event.data.view === "mac") showView("mac");
});

// A scroll that comes with a new terminal height (`wrapHeight`) is the layout's, when the dock grew
// or shrank: a view stuck to the bottom stays there.
els.wrap.addEventListener("scroll", () => {
  if (els.wrap.clientHeight !== wrapHeight) {
    wrapHeight = els.wrap.clientHeight;
    if (state.stickToBottom) {
      els.wrap.scrollTop = els.wrap.scrollHeight;
      return;
    }
  }
  state.stickToBottom = nearBottom();
  els.toBottom.hidden = state.stickToBottom;
  if (state.stickToBottom) shallowHistory();
  else if (els.wrap.scrollTop < els.wrap.clientHeight) deepenHistory();
});
els.toBottom.addEventListener("click", () => {
  state.stickToBottom = true;
  els.wrap.scrollTop = els.wrap.scrollHeight;
  shallowHistory();
});

/** Near the top of the history it has, the page asks for more, up to 3000 lines. */
function deepenHistory() {
  if (state.deepening || state.scroll || state.leaf === null || !els.chat.hidden || !state.text) return;
  const depth = TeraxScreen.deeperLines(state.depth, state.text.split("\n").length);
  if (depth === state.depth) return;
  state.depth = depth;
  state.deepening = true;
  state.versions.screen = null;
  kick();
}

/** Back at the bottom, the screen's worth is enough again; the lines above go with the next screen. */
function shallowHistory() {
  if (state.depth === SCREEN_LINES) return;
  state.depth = SCREEN_LINES;
  state.deepening = false;
  state.versions.screen = null;
  kick();
}

window.addEventListener("resize", applyFont);
document.addEventListener("visibilitychange", () => {
  syncClock();
  if (document.hidden) {
    stopRinger();
    // A locked phone still holds its watch open for a while; tell Terax it is
    // away so alerts come by push meanwhile. The next request clears it.
    watchAbort?.abort();
    goneAway();
  } else {
    tickClocks();
    kick();
    void refreshMac();
    proveAlerts();
    renewNotifications();
    nudgeNotifyButton();
  }
});
window.addEventListener("pagehide", goneAway);
// Notifications are one switch for the browser: a change in another tab of the page holds here too,
// so this tab never turns them back on.
window.addEventListener("storage", (event) => {
  if (event.key !== PREFS_KEY && event.key !== null) return;
  const notify = TeraxScreen.storedNotify(event.newValue);
  if (notify === prefs.notify) return;
  prefs.notify = notify;
  renderSettings();
  renderNotifyButton();
});
window.addEventListener("online", kick);
window.addEventListener("offline", () => linkTrouble(new TypeError("offline")));

// Sessions and Mac views: agent sessions, stats and power controls from MenuTools, asked through
// Terax. Reading them changes nothing in MenuTools. MenuTools leaves optional fields out, so a
// missing key is null.

function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = ICONS[name] ?? ICONS.agent;
  return svg;
}

function fillIcons(root) {
  for (const node of root.querySelectorAll("[data-icon]")) {
    if (!node.firstChild) node.append(icon(node.dataset.icon));
  }
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function num(value) {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function percent(value) {
  const n = num(value);
  return n == null ? "-" : `${Math.round(n)}%`;
}

function compactSpeed(kbps) {
  const n = num(kbps) ?? 0;
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)}G`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)}M`;
  return `${Math.round(n)}K`;
}

function gigabytes(bytes) {
  const n = num(bytes);
  if (n == null) return "";
  return n >= 1e12 ? `${(n / 1e12).toFixed(1)} TB` : `${Math.round(n / 1e9)} GB`;
}

function span(seconds) {
  const total = Math.max(0, Math.round(num(seconds) ?? 0));
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  if (minutes > 0) return `${minutes}m`;
  return `${total}s`;
}

const AGENTS = ["claude", "codex", "cursor", "antigravity"];
const AGENT_NAMES = {
  claude: "Claude",
  codex: "Codex",
  cursor: "Cursor",
  antigravity: "Antigravity",
  gemini: "Gemini",
  opencode: "OpenCode",
  grok: "Grok",
  qwen: "Qwen",
  copilot: "Copilot",
  kimi: "Kimi",
  pi: "Pi",
  agent: "Other agents",
};
const STATE_NAMES = { input: "Input needed", running: "Running", idle: "Idle", done: "Done", ended: "Ended" };
const STATE_ORDER = { input: 0, running: 1, done: 2, idle: 3, ended: 4 };

function sessionState(session) {
  return Object.hasOwn(STATE_NAMES, session.state) ? session.state : "idle";
}

function mark(agent) {
  const node = el("span", `mark ${agent}`);
  node.append(icon(agent));
  return node;
}

// Agents view: every agent on the Mac in three lanes. Agents in Terax's terminals come from the
// watch (live, with Allow and Deny and the agent's own menu as buttons); sessions MenuTools sees
// in other apps are added view only.
const LANES = ["needs", "working", "ended"];
const LANE_EMPTY = {
  needs: "Nothing needs you right now.",
  working: "No agent is working right now.",
  ended: "No finished work to check.",
};
const ENDED_LABELS = { finished: "Finished", exited: "Exited", closed: "Closed", done: "Done", ended: "Ended", idle: "Idle" };

/** A running time: 0:42, 12:05, then 1h 05m. */
function stopwatch(ms) {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  return `${minutes}:${String(seconds).padStart(2, "0")}`;
}

function ago(ms) {
  const seconds = Math.max(0, (Date.now() - ms) / 1000);
  return seconds < 60 ? "just now" : `${span(seconds)} ago`;
}

function outsideApp(session) {
  if (typeof session.app === "string" && session.app) return session.app;
  return session.agent === "cursor" ? "Cursor" : null;
}

/** Every agent as a card, by lane: oldest question first, longest run first, newest end first. */
function agentLanes() {
  const lanes = { needs: [], working: [], ended: [] };
  const info = new Map((state.dash?.agents ?? []).map((entry) => [entry.leaf, entry]));
  const jobs = macJobs();
  for (const terminal of state.terminals) {
    if (!terminal.agentStatus) continue;
    const entry = info.get(terminal.leaf) ?? null;
    const decision = state.decisions.find((item) => item.leaf === terminal.leaf) ?? null;
    const card = {
      key: `t${terminal.leaf}`,
      leaf: terminal.leaf,
      agentKey: ICONS[terminal.agentKey] ? terminal.agentKey : "agent",
      agent: terminal.agent || "Agent",
      title: terminal.title,
      space: terminal.space,
      // The project folder groups it in the pictures, as MenuTools' sessions are; the space names it on its card.
      project: projectName(terminal.project),
      info: entry,
      decision,
      app: null,
      detail: null,
    };
    if (decision || terminal.agentStatus === "waiting") {
      lanes.needs.push({ ...card, lane: "needs", at: entry?.since ?? 0 });
    } else if (terminal.agentStatus === "working" || jobs.has(terminal.leaf)) {
      // Terax counts a turn ended when Claude stops talking; MenuTools sees the background command
      // Claude left running and is waiting on, so the agent is still at work.
      lanes.working.push({ ...card, lane: "working", at: entry?.turnStart ?? 0, jobs: jobs.get(terminal.leaf) ?? 0 });
    } else {
      const ran = entry ? entry.since - entry.turnStart : null;
      // "idle" is a finished turn somebody already looked at, on the Mac or on a phone.
      lanes.ended.push({ ...card, lane: "ended", kind: "finished", at: entry?.since ?? 0, ran, seen: terminal.agentStatus === "idle" });
    }
  }
  for (const entry of state.dash?.ended ?? []) {
    const dismiss = `${entry.id}:${entry.endedAt}`;
    if (state.dismissed.has(dismiss)) continue;
    lanes.ended.push({
      key: dismiss,
      lane: "ended",
      kind: entry.closed ? "closed" : "exited",
      leaf: entry.closed ? null : entry.leaf,
      agentKey: ICONS[entry.agentKey] ? entry.agentKey : "agent",
      agent: entry.agent,
      title: entry.title,
      space: entry.space,
      info: null,
      decision: null,
      app: null,
      detail: null,
      at: entry.endedAt,
      ran: entry.endedAt - entry.startedAt,
      dismiss,
    });
  }
  const sessions = Array.isArray(state.mac?.sessions) ? state.mac.sessions : [];
  const keys = TeraxScreen.sessionKeys(sessions);
  sessions.forEach((session, index) => {
    if (num(session.leaf) != null) return;
    const status = sessionState(session);
    const card = {
      key: keys[index],
      leaf: null,
      agentKey: ICONS[session.agent] ? session.agent : "agent",
      agent: AGENT_NAMES[session.agent] ?? "Agent",
      title: session.name || session.project || AGENT_NAMES[session.agent] || "Session",
      space: session.project || "",
      info: null,
      decision: null,
      app: outsideApp(session) ?? "another app",
      detail: typeof session.detail === "string" ? session.detail : null,
      tasks: TeraxScreen.sessionTasks(session),
      // Terax's opaque name for the session, so checking it here can check it in MenuTools too.
      ref: typeof session.ref === "string" && /^[0-9a-f]{32}$/.test(session.ref) ? session.ref : null,
      at: num(session.since) ?? 0,
    };
    if (status === "input") lanes.needs.push({ ...card, lane: "needs" });
    else if (status === "running") lanes.working.push({ ...card, lane: "working" });
    else lanes.ended.push({ ...card, lane: "ended", kind: status, ran: null });
  });
  lanes.needs.sort((a, b) => a.at - b.at);
  lanes.working.sort((a, b) => a.at - b.at);
  lanes.ended.sort((a, b) => b.at - a.at);
  return lanes;
}

/** A live time that the clock tick keeps current. */
function liveTime(className, from, format, prefix = "") {
  const node = el("span", className);
  if (from > 0) {
    node.dataset.from = String(from);
    node.dataset.format = format;
    node.dataset.prefix = prefix;
  }
  node.textContent = from > 0 ? timeText(from, format, prefix) : "";
  return node;
}

function timeText(from, format, prefix) {
  return prefix + (format === "ago" ? ago(from) : stopwatch(Date.now() - from));
}

function tickClocks() {
  for (const node of els.agentCards.querySelectorAll("[data-from]")) {
    node.textContent = timeText(Number(node.dataset.from), node.dataset.format, node.dataset.prefix);
  }
}

let clockTimer = 0;
function syncClock() {
  const want = prefs.view === "sessions" && !document.hidden && !state.stopped;
  orbit?.setActive(want && prefs.hero === "orbit");
  dial?.setActive(want && prefs.hero !== "orbit" && prefs.hero !== "none");
  if (want && !clockTimer) clockTimer = setInterval(tickClocks, 1000);
  if (!want && clockTimer) {
    clearInterval(clockTimer);
    clockTimer = 0;
  }
}

function cardHead(card) {
  const head = el("div", "a-head");
  const badge = mark(card.agentKey);
  badge.classList.add("big");
  badge.append(accessBadge(card));
  const text = el("div", "a-text");
  text.append(el("span", "a-title", card.title));
  const waiting = card.jobs ? (card.jobs === 1 ? "waiting on a background job" : `waiting on ${card.jobs} background jobs`) : null;
  const sub = [card.agent, card.project || card.space, waiting].filter(Boolean).join(" · ");
  text.append(el("span", "a-sub", sub));
  head.append(badge, text);
  if (card.lane === "working") head.append(liveTime("a-clock", card.at, "clock"));
  if (card.lane === "ended") {
    const kind = card.checked ? "idle" : card.kind;
    head.append(el("span", `a-pill ${kind}`, ENDED_LABELS[kind] ?? "Ended"));
  }
  return head;
}

/**
 * Whether the phone can drive this agent: a pencil for one in Terax's own terminals (type,
 * answer, open its screen), an eye for one MenuTools sees elsewhere (status and details only).
 */
function accessBadge(card) {
  const control = canControl(card);
  const node = el("span", `access ${control ? "control" : "view"}`);
  node.append(icon(control ? "pencil" : "eye"));
  node.setAttribute("role", "img");
  node.setAttribute("aria-label", control ? "In this Terax: you can control it" : `In ${card.app ?? "another app"}: view only`);
  return node;
}

function canControl(card) {
  return card.leaf != null;
}

function cardButton(label, className, onClick) {
  const button = el("button", className, label);
  button.type = "button";
  button.addEventListener("click", onClick);
  return button;
}

function openFromCard(card, mode) {
  if (card.kind === "finished") markSeen(card);
  if (mode) setMode(mode);
  openLeaf(card.leaf);
}

/** Where to go from a card: the terminal (and its chat), or a note that it runs elsewhere. */
function cardActions(card, extra = []) {
  const row = el("div", "a-actions");
  if (card.leaf != null) {
    row.append(cardButton("Open terminal", "a-btn", () => openFromCard(card, "terminal")));
    if (CHAT_AGENTS.includes(card.agentKey) && card.lane !== "needs") {
      row.append(cardButton("Chat", "a-btn", () => openFromCard(card, "chat")));
    }
  } else if (card.app) {
    row.append(el("span", "a-where", `In ${card.app} · view only`));
  }
  row.append(...extra);
  return row.childNodes.length > 0 ? row : null;
}

function quote(text, lines = 3) {
  const node = el("p", `a-quote clamp-${lines}`, text);
  return node;
}

function decisionBody(card) {
  const decision = card.decision;
  const busy = state.answering === decision.id;
  const nodes = [];
  const what = el("div", "a-ask");
  what.append("Wants to use ", el("b", null, decision.tool));
  nodes.push(what);
  if (decision.preview && decision.preview !== decision.tool) {
    nodes.push(el("pre", "a-cmd", decision.preview));
  }
  const pair = el("div", "a-pair");
  const deny = cardButton("Deny", "a-big", () => void decide(decision, { behavior: "deny" }));
  const allow = cardButton("Allow", "a-big primary", () => void decide(decision, { behavior: "allow" }));
  deny.disabled = busy;
  allow.disabled = busy;
  pair.append(deny, allow);
  nodes.push(pair);
  decision.suggestions.forEach((label, index) => {
    const always = cardButton(label, "a-always", () => void decide(decision, { behavior: "allow", remember: index }));
    always.disabled = busy;
    nodes.push(always);
  });
  return nodes;
}

/** The agent's own menu, read from its screen, as buttons that press the keys for you. */
function menuBody(card, found) {
  const asked = TeraxScreen.question(card.info.prompt);
  const menuKey = TeraxScreen.menuKey(asked, found);
  const offer = menuOffer(card.leaf, menuKey);
  const sent = offer !== "open";
  const nodes = [];
  if (asked) nodes.push(el("div", "a-question", asked));
  const held = heldAnswer(card.leaf, menuKey, offer, "a-held");
  if (held) nodes.push(held);
  const list = el("div", "a-options");
  found.options.forEach((option, index) => {
    const button = el("button", "a-option");
    button.type = "button";
    button.disabled = sent;
    if (index === found.selected) button.classList.add("selected");
    if (option.checked) button.classList.add("checked");
    const badge = el("span", "a-key", option.checked ? "✓" : option.number === null ? "→" : String(option.number));
    const text = el("span", "a-option-text");
    text.append(el("span", "a-option-label", option.typed ? "Type an answer" : option.label));
    if (option.detail) text.append(el("span", "a-option-detail", option.detail));
    button.append(badge, text);
    button.addEventListener("click", () => void answerFromCard(card, found, index));
    list.append(button);
  });
  nodes.push(list);
  return nodes;
}

async function answerFromCard(card, found, index) {
  const option = found.options[index];
  const key = TeraxScreen.menuKey(TeraxScreen.question(card.info.prompt), found);
  if (menuOffer(card.leaf, key) !== "open") return;
  // The free-text row takes only the pointer; the answer is typed in the terminal's input. Focus
  // inside the tap itself, or iOS will not open the keyboard.
  if (option.typed) {
    openFromCard(card, "terminal");
    els.input.placeholder = typeHint();
    els.input.focus();
  }
  await answerMenu(card.leaf, key, TeraxScreen.answerKeys(found, index, card.agentKey));
}

function needsCard(card) {
  const node = el("article", "acard needs");
  const found = card.decision || !card.info?.prompt ? null : TeraxScreen.choices(card.info.prompt);
  const kicker = el("div", "a-kicker");
  kicker.append(el("span", "a-kind", card.decision ? "Permission" : found ? "Question" : "Needs you"));
  kicker.append(liveTime("a-wait", card.at, "clock", "waiting "));
  node.append(kicker, cardHead(card));
  if (card.decision) {
    node.append(...decisionBody(card));
  } else if (found) {
    node.append(...menuBody(card, found));
  } else {
    const text = card.info?.last || card.detail;
    if (text) node.append(quote(text, 4));
    if (card.leaf != null) node.append(el("p", "a-hint", "Answer it in the terminal."));
  }
  const subs = subagentLine(card);
  if (subs) node.append(subs);
  const shells = shellLine(card);
  if (shells) node.append(shells);
  const actions = cardActions(card);
  if (actions) node.append(actions);
  return node;
}

// Lines a card shows of its sub-agents or shells; the sheet a tap opens lists them all.
const CARD_LIST = 3;

/** Subagents still running in this turn: the count and the first few by what they were asked. */
function subagentLine(card) {
  const count = subagentCount(card);
  if (count <= 0) return null;
  const names = tasksOf(card)?.subagentNames ?? [];
  return listLine(card, "subagents", `${count} ${count === 1 ? "sub-agent" : "sub-agents"} running`, names, count);
}

/** Background shells the agent left running: from its transcript, or MenuTools' count when higher. */
function shellLine(card) {
  const count = shellCount(card);
  if (count <= 0) return null;
  const names = shellsOf(card).map((shell) => shell.description || shell.command);
  return listLine(card, "shells", `${count} background ${count === 1 ? "shell" : "shells"} running`, names, count);
}

function listLine(card, part, title, names, count) {
  const node = el("button", part === "shells" ? "a-subs a-shells" : "a-subs");
  node.type = "button";
  node.append(el("b", null, title));
  for (const name of names.slice(0, CARD_LIST)) node.append(el("span", null, name));
  const rest = count - Math.min(names.length, CARD_LIST);
  if (rest > 0) node.append(el("span", "more", `${rest} more`));
  node.addEventListener("click", () => showAgentDetail(card.key, part));
  return node;
}

/** Subagents and shells: from Terax's transcript brief for its own agents, else from MenuTools. */
function tasksOf(card) {
  return card.info ?? card.tasks ?? null;
}

function subagentCount(card) {
  return tasksOf(card)?.subagents ?? 0;
}

function shellsOf(card) {
  const list = tasksOf(card)?.shellList;
  return Array.isArray(list) ? list : [];
}

function shellCount(card) {
  return Math.max(tasksOf(card)?.shells ?? 0, card.jobs ?? 0);
}

/** The sheet a tapped sub-agent or shell mark opens: everything Terax knows about them. */
function showAgentDetail(key, part) {
  const lanes = agentLanes();
  const card = LANES.flatMap((lane) => lanes[lane]).find((item) => item.key === key);
  if (!card) return;
  const rows = [];
  let title;
  let note;
  if (part === "shells") {
    const count = shellCount(card);
    const shells = shellsOf(card);
    title = `${count} background ${count === 1 ? "shell" : "shells"}`;
    for (const shell of shells) {
      const row = el("div", "detail-row shell");
      row.append(el("b", null, shell.description || "Background command"), el("code", null, shell.command));
      rows.push(row);
    }
    if (count > shells.length) {
      const missing = card.info
        ? shells.length ? `${count - shells.length} more that Terax did not read from the transcript.` : "Their commands are not in the part of the transcript Terax reads."
        : `${count - shells.length} more not listed.`;
      rows.push(el("p", "detail-note", missing));
    }
    note = card.info
      ? "Commands Claude started in the background and has not been told ended."
      : "Shells Claude has open, servers included, as MenuTools sees them.";
  } else {
    const count = subagentCount(card);
    const tasks = tasksOf(card);
    const list = Array.isArray(tasks?.subagentList) ? tasks.subagentList : (tasks?.subagentNames ?? []).map((name) => ({ description: name }));
    title = `${count} ${count === 1 ? "sub-agent" : "sub-agents"}`;
    for (const item of list) {
      const row = el("div", "detail-row sub");
      row.append(el("b", null, item.description));
      const kind = [item.type, item.model].filter(Boolean).join(" · ");
      if (kind) row.append(el("span", "detail-kind", kind));
      if (item.activity) row.append(el("code", null, item.activity));
      rows.push(row);
    }
    if (count > list.length) rows.push(el("p", "detail-note", `${count - list.length} more not named here.`));
    note = card.info ? "Still running, read from the agent's transcript." : "Still running, as MenuTools sees them.";
  }
  const actions = [];
  if (card.leaf != null) actions.push(["Open terminal", () => openFromCard(card, "terminal")]);
  openInfo(`${title} of ${card.agent}`, note, rows, actions);
}

function workingCard(card) {
  const node = el("article", "acard working");
  node.append(cardHead(card));
  if (card.info?.activity) {
    const chip = el("span", "a-activity");
    chip.append(el("span", "a-live"), el("span", null, card.info.activity));
    node.append(chip);
  }
  const subs = subagentLine(card);
  if (subs) node.append(subs);
  const shells = shellLine(card);
  if (shells) node.append(shells);
  if (card.info?.last) node.append(quote(card.info.last));
  const actions = cardActions(card);
  if (actions) node.append(actions);
  return node;
}

function stat(label, value) {
  const node = el("div", "a-stat");
  node.append(el("span", null, label), el("b", null, value));
  return node;
}

function endedCard(card) {
  const node = el("article", "acard ended");
  node.append(cardHead(card));
  if (card.info?.last) node.append(quote(card.info.last));
  const stats = el("div", "a-stats");
  if (card.at > 0) stats.append(stat(card.kind === "finished" ? "Finished" : "Ended", ago(card.at)));
  if (card.ran != null && card.ran > 0) stats.append(stat("Ran", span(card.ran / 1000)));
  if (card.info?.files != null) stats.append(stat("Files", String(card.info.files)));
  if (stats.childNodes.length > 0) node.append(stats);
  const shells = card.info ? shellLine(card) : null;
  if (shells) node.append(shells);
  const extra = [];
  if (card.dismiss) {
    extra.push(
      cardButton("Dismiss", "a-btn quiet", () => {
        state.dismissed.add(card.dismiss);
        if (state.focus === card.key) state.focus = null;
        renderAgents();
      }),
    );
  }
  if (isDone(card)) {
    extra.push(
      cardButton("Mark checked", "a-btn quiet", () => {
        markSeen(card);
        if (card.kind === "finished") kick();
        renderAgents();
      }),
    );
  }
  const actions = cardActions(card, extra);
  if (actions) node.append(actions);
  return node;
}

function laneEmpty(lane, lanes) {
  const node = el("div", "a-empty");
  if (lane === "needs") {
    const working = lanes.working.length;
    node.append(el("b", null, "All clear"));
    node.append(el("span", null, working > 0 ? `${working} ${working === 1 ? "agent is" : "agents are"} working.` : LANE_EMPTY.needs));
  } else {
    node.append(el("span", null, LANE_EMPTY[lane]));
  }
  return node;
}

/** A finished turn nobody has checked yet. Every other ended agent (checked, exited, closed) is idle. */
function isDone(card) {
  return !card.checked && (card.kind === "finished" || card.kind === "done");
}

/** What a lane counts: the Done lane only what is still to check, never its idle agents. */
function laneSize(lanes, lane) {
  return lane === "ended" ? lanes.ended.filter(isDone).length : lanes[lane].length;
}

/** Idle agents under the Done lane, folded until opened. */
function idleGroup(cards) {
  const node = el("details", "a-idle");
  node.open = state.idleOpen;
  node.append(el("summary", null, `Idle \u00b7 ${cards.length}`));
  node.addEventListener("toggle", () => {
    state.idleOpen = node.open;
  });
  const list = el("div", "agent-cards");
  list.append(...cards.map(endedCard));
  node.append(list);
  return node;
}

/** The lane the view opens on: the first one with anything in it, needs first. */
function defaultLane(lanes) {
  return LANES.find((lane) => laneSize(lanes, lane) > 0) ?? "needs";
}

function renderAgentsCount(lanes = agentLanes()) {
  const needs = lanes.needs.length;
  const shown = needs || lanes.working.length;
  els.sessionsCount.hidden = shown === 0;
  els.sessionsCount.textContent = String(shown);
  els.sessionsCount.classList.toggle("alert", needs > 0);
}

// The orbit: one planet per card. A finished agent stays on its ring until it is checked (here,
// by opening it, or in MenuTools, which reports it idle), then joins the belt with exited ones.
let orbit = null;
let dial = null;

/** A project folder name from Terax, if it is a plain one. */
function projectName(value) {
  return typeof value === "string" && value.length > 0 && value.length <= 120 && !/[\\/]/.test(value) ? value : null;
}

/** The group a card is drawn in: its project folder, else its space or app. */
function groupOf(card) {
  return card.project || card.space || card.app || "Other";
}

/**
 * Checks a finished agent here and on the Mac: a Terax agent with the next watch, a session
 * elsewhere through MenuTools, which then stops showing it as finished.
 */
function markSeen(card) {
  state.checked.add(checkKey(card));
  if (card.kind === "finished" && typeof card.leaf === "number") state.seenLeaves.add(card.leaf);
  else if (card.kind === "done" && card.ref) {
    api("mac.action", { name: "seen", ref: card.ref })
      .then(() => refreshMac())
      .catch(() => {});
  }
}

function checkKey(card) {
  return `${card.key}:${card.at}`;
}

/** MenuTools shows a finished agent idle once somebody checked it there; only a report made after the finish counts. */
function checkedOnMac(checks, card) {
  if (checks.get(card.leaf) !== "idle") return false;
  const updatedAt = num(state.mac?.updatedAt);
  return updatedAt != null && updatedAt >= (card.at || 0) + MAC_SETTLE_MS;
}

/** Terax agents MenuTools sees waiting on background commands, by pane: how many. */
function macJobs() {
  const jobs = new Map();
  for (const session of Array.isArray(state.mac?.sessions) ? state.mac.sessions : []) {
    const leaf = num(session.leaf);
    const count = num(session.jobs);
    if (leaf != null && count != null && count > 0 && sessionState(session) === "running") jobs.set(leaf, count);
  }
  return jobs;
}

function macStates() {
  const states = new Map();
  for (const session of Array.isArray(state.mac?.sessions) ? state.mac.sessions : []) {
    const leaf = num(session.leaf);
    if (leaf != null) states.set(leaf, sessionState(session));
  }
  return states;
}

function workedOf(info) {
  return info ? Math.max(0, info.since - info.turnStart - (info.waited ?? 0)) : 0;
}

function orbitBodies(lanes) {
  const bodies = [];
  const add = (card, status, extra) => {
    const words = { needs: "needs you", working: "working", done: "finished", belt: "resting" };
    bodies.push({
      key: card.key,
      project: groupOf(card),
      status,
      agentKey: card.agentKey,
      name: card.agent,
      label: `${card.agent}, ${card.title}, ${words[status]}`,
      ask: null,
      files: card.info?.files ?? null,
      base: null,
      worked: 0,
      waitFrom: null,
      restFrom: null,
      exited: false,
      subagents: subagentCount(card),
      shells: shellCount(card),
      control: canControl(card),
      ...extra,
    });
  };
  for (const card of lanes.needs) add(card, "needs", { worked: workedOf(card.info), waitFrom: card.at || null, ask: askOf(card) });
  for (const card of lanes.working) {
    const info = card.info;
    add(card, "working", { base: info ? info.turnStart + (info.waited ?? 0) : card.at || Date.now() });
  }
  for (const card of lanes.ended) {
    if (isDone(card)) {
      add(card, "done", { worked: card.info ? workedOf(card.info) : card.ran ?? 0, restFrom: card.at || null, subagents: 0 });
    } else {
      const exited = card.kind === "exited" || card.kind === "closed" || card.kind === "ended";
      add(card, "belt", { exited, worked: card.info ? workedOf(card.info) : card.ran ?? 0, restFrom: card.at || null, subagents: 0, shells: exited ? 0 : shellCount(card) });
    }
  }
  return bodies;
}

/** What an asking agent wants, in one line: the held permission, else the question on its screen. */
function askOf(card) {
  const decision = card.decision;
  if (decision) return decision.preview && decision.preview !== decision.tool ? `${decision.tool}: ${decision.preview}` : decision.tool;
  const asked = card.info?.prompt ? globalThis.TeraxScreen?.question(card.info.prompt) : null;
  return asked || null;
}

function orbitSun(lanes) {
  const needs = lanes.needs.length;
  if (needs) return { count: needs, label: needs === 1 ? "needs you" : "need you", kind: "needs" };
  if (lanes.working.length) return { count: lanes.working.length, label: "working", kind: "working" };
  const done = laneSize(lanes, "ended");
  if (done) return { count: done, label: "done", kind: "ended" };
  return { count: 0, label: lanes.ended.length ? "resting" : "no agents", kind: "" };
}

function pickHero(hero) {
  if (!HEROES.includes(hero) || prefs.hero === hero) return;
  prefs.hero = hero;
  // Without a picture nothing could clear a project or agent picked in one.
  if (hero === "none") {
    state.focus = null;
    state.project = null;
  }
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderAgents();
  syncClock();
}

function renderOrbit(lanes) {
  els.sessionsView.dataset.hero = prefs.hero;
  for (const item of els.heroMenu.querySelectorAll("[data-hero]")) item.setAttribute("aria-checked", String(item.dataset.hero === prefs.hero));
  const onOrbit = prefs.hero === "orbit";
  const none = prefs.hero === "none";
  els.orbit.hidden = !onOrbit;
  els.dial.hidden = onOrbit || none;
  if (none) return;
  if (!onOrbit) {
    if (!dial && globalThis.TeraxDials) {
      dial = new TeraxDials.Dial(els.dial, {
        pick: pickPlanet,
        project: pickProject,
        detail: showAgentDetail,
        clear: clearFocus,
        lane: (lane) => {
          state.focus = null;
          showLane(lane);
        },
      });
      syncClock();
    }
    dial?.setKind(prefs.hero);
    dial?.update(orbitBodies(lanes), { focus: state.focus, project: state.project, sun: orbitSun(lanes) });
    return;
  }
  if (!orbit && globalThis.TeraxOrbit) {
    orbit = new TeraxOrbit.Orbit(els.orbit, { icon, pick: pickPlanet, project: pickProject, clear: clearFocus });
    syncClock();
  }
  orbit?.update(orbitBodies(lanes), { focus: state.focus, project: state.project, sun: orbitSun(lanes) });
}

function heroMenu(open) {
  els.heroMenu.hidden = !open;
  els.heroButton.setAttribute("aria-expanded", String(open));
}

/**
 * A tap beside the picked things in the picture or on the page steps back one level: the picked
 * agent goes first and its project stays picked; with no agent picked, the project goes.
 */
function clearFocus() {
  if (state.focus) state.focus = null;
  else if (state.project) state.project = null;
  else return;
  renderAgents();
}

function pickPlanet(key) {
  state.focus = state.focus === key ? null : key;
  renderAgents();
}

function pickProject(name) {
  state.project = state.project === name ? null : name;
  state.focus = null;
  renderAgents();
}

function inProject(lanes, project) {
  if (!project) return lanes;
  const keep = (card) => groupOf(card) === project;
  return { needs: lanes.needs.filter(keep), working: lanes.working.filter(keep), ended: lanes.ended.filter(keep) };
}

function renderAgents() {
  const all = agentLanes();
  const checks = macStates();
  for (const card of all.ended) {
    if (card.kind === "finished") card.checked = card.seen || state.checked.has(checkKey(card)) || checkedOnMac(checks, card);
    else if (card.kind === "done") card.checked = state.checked.has(checkKey(card));
  }
  renderAgentsCount(all);
  if (prefs.view !== "sessions") return;
  renderOrbit(all);
  const lanes = inProject(all, state.project);
  const focused = state.focus ? LANES.flatMap((lane) => lanes[lane]).find((card) => card.key === state.focus) : null;
  if (state.focus && !focused) {
    state.focus = null;
    renderOrbit(all);
  }
  if (focused) state.lane = focused.lane;
  if (!LANES.includes(state.lane)) state.lane = defaultLane(lanes);
  for (const button of els.lanes.querySelectorAll("[data-lane]")) {
    const lane = button.dataset.lane;
    button.setAttribute("aria-pressed", String(lane === state.lane));
    button.classList.toggle("hot", lane === "needs" && lanes.needs.length > 0);
    button.querySelector(".lane-count").textContent = String(laneSize(lanes, lane));
  }
  const build = { needs: needsCard, working: workingCard, ended: endedCard }[state.lane];
  if (focused) {
    const card = build(focused);
    card.classList.add("focus");
    const more = lanes[state.lane].length - 1;
    const back = cardButton(more > 0 ? `Show all ${more + 1}` : "Show the lane", "a-showall", () => {
      state.focus = null;
      renderAgents();
    });
    els.agentCards.replaceChildren(card, back);
    return;
  }
  const idle = state.lane === "ended" ? lanes.ended.filter((card) => !isDone(card)) : [];
  const cards = state.lane === "ended" ? lanes.ended.filter(isDone) : lanes[state.lane];
  const nodes = cards.length > 0 ? cards.map(build) : [laneEmpty(state.lane, lanes)];
  if (idle.length > 0) nodes.push(idleGroup(idle));
  els.agentCards.replaceChildren(...nodes);
}

function showLane(lane) {
  if (!LANES.includes(lane) || (state.lane === lane && !state.focus)) return;
  state.lane = lane;
  state.focus = null;
  renderAgents();
  els.sessionsView.scrollTop = 0;
}

function cell(label, value, options = {}) {
  const size = options.full ? " full" : options.wide ? " wide" : "";
  const node = el("div", `cell${size}${options.hot ? " hot" : ""}`);
  node.append(el("span", "cell-label", label), el("span", "cell-value", value));
  return node;
}

function renderStats(stats, battery) {
  const s = stats ?? {};
  const temperature = num(s.temperature);
  const cells = [
    cell("CPU", percent(s.cpu)),
    cell("GPU", percent(s.gpu)),
    cell("RAM", num(s.memoryUsedGB) == null ? percent(s.memory) : `${num(s.memoryUsedGB).toFixed(1)}G`),
    cell("TEMP", temperature == null ? "-" : `${Math.round(temperature)}\u00b0C`, { hot: temperature != null && temperature >= 85 }),
    cell("NET", `\u2193${compactSpeed(s.downKBps)}  \u2191${compactSpeed(s.upKBps)}`, { wide: true }),
  ];
  if (battery != null) cells.push(cell("BAT", `${num(battery.percent) == null ? "-" : `${num(battery.percent)}%`}${battery.charging ? " +" : ""}`));
  const disk = s.disk;
  if (disk != null) {
    cells.push(cell("DISK", `${percent(disk.usedPercent)} \u00b7 ${gigabytes(disk.freeBytes)} free`, battery != null ? { wide: true } : { full: true }));
  }
  els.macCells.replaceChildren(...cells);

  const history = Array.isArray(s.cpuHistory) ? s.cpuHistory.map(num).filter((v) => v != null) : [];
  const step = history.length > 1 ? 100 / (history.length - 1) : 0;
  els.macSpark.setAttribute(
    "points",
    history.map((value, i) => `${(i * step).toFixed(2)},${(24 - (Math.min(100, Math.max(0, value)) / 100) * 22 - 1).toFixed(2)}`).join(" "),
  );
  const foot = [];
  if (num(s.uptime) != null) foot.push(`Up ${span(s.uptime)}`);
  if (num(s.load1) != null) foot.push(`Load ${num(s.load1).toFixed(2)}`);
  if (s.memoryPressure != null) foot.push(`Memory ${String(s.memoryPressure).toLowerCase()}`);
  if (battery?.timeRemaining != null && !battery.pluggedIn) foot.push(`${battery.timeRemaining} left`);
  els.macFoot.textContent = foot.join(" · ");
}

function timedSub(entry) {
  if (entry?.on !== true) return "Off";
  return entry.remaining == null ? "On" : `${span(entry.remaining)} left`;
}

function setTile(tile, on, sub) {
  tile.classList.toggle("on", on);
  if (tile instanceof HTMLButtonElement) tile.setAttribute("aria-pressed", String(on));
  tile.querySelector(".tile-sub").textContent = sub;
}

function renderPower(power) {
  const p = power ?? {};
  const helper = p.helper === true;
  const tiles = els.tiles;
  setTile(tiles.awake, p.awake?.on === true, timedSub(p.awake));
  setTile(tiles.lid, p.lid?.on === true, helper || p.lid?.on === true ? timedSub(p.lid) : "Needs helper");
  setTile(tiles.lowPower, p.lowPower === true, helper ? (p.lowPower === true ? "On" : "Off") : "Needs helper");
  tiles.awake.disabled = state.macBusy;
  tiles.lid.disabled = state.macBusy || (!helper && p.lid?.on !== true);
  tiles.lowPower.disabled = state.macBusy || !helper;
  setTile(els.vpnTile, p.vpn === true, p.vpn === true ? "On" : "Off");
  setTile(els.spoofTile, p.spoofDPI === true, p.spoofDPI === true ? "On" : "Off");
  els.lidError.textContent = p.lid?.error ?? "";
  els.lidError.hidden = p.lid?.error == null;
  els.helperNote.hidden = helper;
  renderAfterDone(p.afterDone);
}

// Sleep when done and Punch me when done: one-shot switches. "Done" means no session runs and
// none has waited for input under 5 minutes; MenuTools then waits a minute (20 s for the alarm).
function renderAfterDone(afterDone) {
  const d = afterDone ?? {};
  const busy = typeof d.busy === "string" && d.busy ? d.busy : null;
  const ringing = d.alarm === true;
  setTile(els.sleepDone, d.sleep === true, d.sleep === true ? (busy ?? "Soon") : "Off");
  setTile(els.wakeDone, d.wake === true || ringing, ringing ? "Ringing · tap to stop" : d.wake === true ? (busy ?? "Soon") : "Off");
  els.wakeDone.classList.toggle("ringing", ringing);
  els.sleepDone.disabled = state.macBusy;
  els.wakeDone.disabled = state.macBusy;
}

// Rings whatever view is open, so an alarm reaches a phone left on a terminal.
// A hidden page leaves the ringing to the alarm push, and syncs again when it is shown.
function syncRinger(afterDone) {
  if (afterDone?.alarm === true && !document.hidden) startRinger();
  else stopRinger();
}

// The phone's own ringing: a two-tone chime and a vibration pattern every 1.6 s. iOS lets a page
// make sound only after a tap, so the context is made on the first tap anywhere and resumed here.
let audio = null;
function primeAudio() {
  if (audio || !globalThis.AudioContext) return;
  try {
    audio = new AudioContext();
  } catch {
    audio = null;
  }
}
document.addEventListener("pointerdown", primeAudio, { once: true, passive: true });

function chime() {
  if (!audio) return;
  if (audio.state === "suspended") void audio.resume().catch(() => {});
  if (audio.state !== "running") return;
  const at = audio.currentTime;
  for (const [offset, freq] of [
    [0, 880],
    [0.18, 1175],
  ]) {
    const osc = audio.createOscillator();
    const gain = audio.createGain();
    osc.type = "sine";
    osc.frequency.value = freq;
    gain.gain.setValueAtTime(0.0001, at + offset);
    gain.gain.exponentialRampToValueAtTime(0.4, at + offset + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, at + offset + 0.5);
    osc.connect(gain).connect(audio.destination);
    osc.start(at + offset);
    osc.stop(at + offset + 0.55);
  }
}

function startRinger() {
  if (state.ringer != null) return;
  const beat = () => {
    chime();
    try {
      navigator.vibrate?.([300, 150, 300]);
    } catch {}
  };
  beat();
  state.ringer = setInterval(beat, 1600);
}

function stopRinger() {
  if (state.ringer == null) return;
  clearInterval(state.ringer);
  state.ringer = null;
  try {
    navigator.vibrate?.(0);
  } catch {}
}

function clock(ms) {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

// Shows when MenuTools built the data on screen. A tapped refresh is confirmed for a few seconds.
function renderFresh() {
  const updatedAt = num(state.mac?.updatedAt);
  const just = !state.refreshing && Date.now() - state.refreshedAt < 4000;
  for (const bar of els.fresh) {
    const label = bar.querySelector(".fresh-label");
    const button = bar.querySelector(".refresh");
    label.textContent = state.refreshing
      ? "Asking the Mac for fresh data\u2026"
      : just && updatedAt != null
        ? `Refreshed from the Mac at ${clock(updatedAt)}`
        : updatedAt != null
          ? `Updated ${clock(updatedAt)}`
          : state.mac == null
            ? "Not connected to MenuTools"
            : "Waiting for the Mac";
    label.classList.toggle("just", just);
    button.disabled = state.refreshing;
    button.classList.toggle("busy", state.refreshing);
    button.classList.toggle("done", just);
    button.querySelector(".refresh-text").textContent = state.refreshing ? "Refreshing" : just ? "Fresh" : "Refresh";
    const glyph = button.querySelector(".icon");
    const want = just ? "check" : "refresh";
    if (glyph.dataset.icon !== want) {
      glyph.dataset.icon = want;
      glyph.replaceChildren(icon(want));
    }
  }
}

// Status polls, refreshes and actions all write `state.mac`; a reply that may be older than the one
// on screen is dropped. start() stops the page before any of them when screen.js did not load.
const macReplies = globalThis.TeraxScreen ? TeraxScreen.macReplies() : null;

async function refreshFromMac() {
  if (state.refreshing || state.stopped) return;
  state.refreshing = true;
  renderFresh();
  const ticket = macReplies.begin("status");
  try {
    const status = await api("mac.status", { refresh: true });
    if (macReplies.settle(ticket, true)) state.mac = status;
    state.refreshedAt = Date.now();
    renderMac();
    setTimeout(renderFresh, 4100);
  } catch (error) {
    macReplies.settle(ticket, false);
    if (macRefused(error)) {
      toast("MenuTools sharing is off in Terax");
    } else if (error instanceof ApiError && error.status === 503) {
      showMacMissing(error.message);
    } else {
      handleError(error);
      toast(error.message || "Could not refresh", true);
    }
  } finally {
    state.refreshing = false;
    renderFresh();
  }
}

// The Rest button sits in the header so its light shows on every view. Its state always comes
// from the Mac; while a change is on its way the button shows where it is going.
function renderRest() {
  const known = state.mac != null && !state.stopped;
  els.restToggle.hidden = !known;
  if (!known) return;
  const on = state.restPending ?? state.mac.power?.rest?.on === true;
  els.restToggle.setAttribute("aria-pressed", String(on));
  els.restToggle.setAttribute("aria-label", on ? "Rest mode is on. Tap to wake the Mac." : "Rest mode. Tap to turn the Mac's screen off.");
  els.restToggle.disabled = state.restPending != null;
}

function renderMac() {
  renderRest();
  renderFresh();
  const status = state.mac;
  if (status == null) return;
  syncRinger(status.power?.afterDone);
  renderAgents();
  if (prefs.view !== "mac") return;
  els.macEmpty.hidden = true;
  els.macBody.hidden = false;
  renderStats(status.stats, status.battery ?? null);
  renderPower(status.power);
}

/** Terax refuses MenuTools data while its sharing switch is off; then only terminals show. */
function setMacShared(shared) {
  if (state.macOff === !shared) return;
  state.macOff = !shared;
  for (const button of els.views) {
    if (button.dataset.view === "mac") button.hidden = !shared;
  }
  if (shared) return;
  state.mac = null;
  stopRinger();
  renderRest();
  renderAgents();
  if (prefs.view === "mac") showView("terminals");
}

function macRefused(error) {
  if (!(error instanceof ApiError && error.status === 403)) return false;
  setMacShared(false);
  return true;
}

function showMacMissing(message) {
  state.mac = null;
  stopRinger();
  renderRest();
  renderFresh();
  renderAgents();
  els.macEmpty.textContent = `${message} Open MenuTools on the Mac to see stats and power controls.`;
  els.macEmpty.hidden = false;
  els.macBody.hidden = true;
}

async function refreshMac() {
  if (state.stopped || document.hidden) return;
  const ticket = macReplies.begin("status");
  try {
    const status = await api("mac.status");
    setMacShared(true);
    if (!macReplies.settle(ticket, true)) return;
    state.mac = status;
    renderMac();
  } catch (error) {
    macReplies.settle(ticket, false);
    if (macRefused(error)) return;
    if (error instanceof ApiError && error.status === 503) {
      showMacMissing(error.message);
      return;
    }
    handleError(error);
  }
}

function macLoop() {
  const tick = async () => {
    if (state.stopped) return;
    if (!document.hidden) await refreshMac();
    setTimeout(tick, prefs.view === "terminals" || state.macOff ? MAC_ALERT_INTERVAL_MS : MAC_INTERVAL_MS);
  };
  void tick();
}

function macAction(params) {
  return macQueued(async () => {
    state.macBusy = true;
    renderMac();
    const ticket = macReplies.begin("action");
    try {
      const status = await api("mac.action", params);
      macReplies.settle(ticket, true);
      state.mac = status;
    } catch (error) {
      macReplies.settle(ticket, false);
      // MenuTools refusing an action (400), being closed (503) or not shared (403) says nothing about the link.
      if (macRefused(error)) return;
      if (!(error instanceof ApiError && (error.status === 400 || error.status === 503))) handleError(error);
      toast(error.message || "Could not change that", true);
    } finally {
      state.macBusy = false;
      renderMac();
    }
  });
}

function showView(view, refresh = true) {
  heroMenu(false);
  const next = VIEWS.includes(view) ? view : "terminals";
  // Coming back to Agents opens the lane that matters now.
  if (next === "sessions" && prefs.view !== "sessions") {
    state.lane = null;
    state.focus = null;
  }
  prefs.view = next;
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  document.body.dataset.view = prefs.view;
  for (const button of els.views) button.setAttribute("aria-selected", String(button.dataset.view === prefs.view));
  renderTabs();
  renderMode();
  renderDecision();
  if (prefs.view === "terminals") applyFont();
  else renderMac();
  renderAgents();
  syncClock();
  renderAlerts();
  proveAlerts();
  if (!refresh) return;
  kick();
  if (prefs.view !== "terminals") void refreshMac();
}

/** A question with one destructive answer; Cancel is the sheet's own button. */
function openConfirm(title, message, action, run) {
  els.sheetTitle.textContent = title;
  els.sheetCancel.textContent = "Cancel";
  els.sheetOptions.className = "sheet-options single";
  const button = el("button", "danger", action);
  button.type = "button";
  button.addEventListener("click", () => {
    closeSheet();
    run();
  });
  els.sheetOptions.replaceChildren(el("p", "sheet-message", message), button);
  els.sheet.hidden = false;
}

function openSheet(title, choices) {
  els.sheetTitle.textContent = title;
  els.sheetCancel.textContent = "Cancel";
  els.sheetOptions.className = "sheet-options";
  els.sheetOptions.replaceChildren(
    ...choices.map(([label, run]) => {
      const button = el("button", null, label);
      button.type = "button";
      button.addEventListener("click", () => {
        closeSheet();
        run();
      });
      return button;
    }),
  );
  els.sheet.hidden = false;
}

/** A sheet that only tells: a note, rows of detail, optional actions, and Close. */
function openInfo(title, note, rows, actions = []) {
  els.sheetTitle.textContent = title;
  els.sheetCancel.textContent = "Close";
  els.sheetOptions.className = "sheet-options single";
  const list = el("div", "detail-list");
  list.append(...rows);
  const nodes = [];
  if (note) nodes.push(el("p", "sheet-message", note));
  nodes.push(list);
  for (const [label, run] of actions) {
    const button = el("button", null, label);
    button.type = "button";
    button.addEventListener("click", () => {
      closeSheet();
      run();
    });
    nodes.push(button);
  }
  els.sheetOptions.replaceChildren(...nodes);
  els.sheet.hidden = false;
}

function closeSheet() {
  els.sheet.hidden = true;
}

function timedTile(name, title) {
  const on = state.mac?.power?.[name]?.on === true;
  if (on) {
    void macAction({ name, on: false });
    return;
  }
  openSheet(
    title,
    DURATIONS.map(([minutes, label]) => [label, () => void macAction({ name, on: true, minutes })]),
  );
}

fillIcons(document);
for (const button of els.views) button.addEventListener("click", () => showView(button.dataset.view));
for (const button of els.lanes.querySelectorAll("[data-lane]")) button.addEventListener("click", () => showLane(button.dataset.lane));
els.heroButton.addEventListener("click", () => heroMenu(els.heroMenu.hidden));
for (const item of els.heroMenu.querySelectorAll("[data-hero]")) {
  item.addEventListener("click", () => {
    heroMenu(false);
    pickHero(item.dataset.hero);
  });
}
// A tap anywhere else closes the picture menu; one outside a picked agent (its drop or planet,
// or its card) lets it go.
document.addEventListener("pointerdown", (event) => {
  if (!els.heroMenu.hidden && !event.target.closest?.(".hero-pick")) heroMenu(false);
});
els.sessionsView.addEventListener("click", (event) => {
  if ((!state.focus && !state.project) || event.target.closest?.(".acard, .lanes-bar, .dial-host, .orbit-host, button, a, summary")) return;
  clearFocus();
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !els.heroMenu.hidden) {
    heroMenu(false);
    els.heroButton.focus();
  }
});
for (const bar of els.fresh) bar.querySelector(".refresh").addEventListener("click", () => void refreshFromMac());
els.sheetCancel.addEventListener("click", closeSheet);
els.sheet.addEventListener("click", (event) => {
  if (event.target === els.sheet) closeSheet();
});
els.restToggle.addEventListener("click", () => {
  if (state.restPending != null) return;
  const on = els.restToggle.getAttribute("aria-pressed") !== "true";
  state.restPending = on;
  renderRest();
  void macAction({ name: "rest", on }).finally(() => {
    state.restPending = null;
    renderRest();
  });
});
els.tiles.awake.addEventListener("click", () => timedTile("awake", "Keep the Mac awake for"));
els.tiles.lid.addEventListener("click", () => timedTile("lid", "Keep running with the lid closed for"));
els.tiles.lowPower.addEventListener("click", () =>
  macAction({ name: "lowPower", on: state.mac?.power?.lowPower !== true }),
);
els.sleepDone.addEventListener("click", () =>
  macAction({ name: "sleepWhenDone", on: state.mac?.power?.afterDone?.sleep !== true }),
);
els.wakeDone.addEventListener("click", () => {
  const after = state.mac?.power?.afterDone ?? {};
  stopRinger();
  if (after.alarm === true) return macAction({ name: "alarm", on: false });
  return macAction({ name: "wakeWhenDone", on: after.wake !== true });
});

async function pairWith(pairingKey, viaTelegram = false) {
  const again = viaTelegram ? "open Terax again from the Telegram bot" : "scan the code again";
  try {
    const paired = await TeraxCrypto.pair(TeraxCrypto.unhex(pairingKey), (body) => post("/api/pair", {}, body));
    device = { id: paired.id, secret: TeraxCrypto.hex(paired.secret) };
    storageSet(localStorage, DEVICE_KEY, JSON.stringify(device));
    storageRemove(sessionStorage, PENDING_KEY);
    return null;
  } catch (error) {
    if (!(error instanceof ApiError)) return "Could not reach Terax. Check the connection and reload this page.";
    storageRemove(sessionStorage, PENDING_KEY);
    if (error.status === 409) return `Terax already has four phones paired. Remove one in Terax, then ${again}.`;
    device = loadDevice();
    if (device) return null;
    return viaTelegram
      ? "This sign-in was already used or has expired. Close this window and open Terax again from the bot."
      : "This code was already used or has expired. In Terax, show a new code and scan it.";
  }
}

/**
 * Pairing from inside Telegram: Terax checks Telegram's signed launch data and, for its owner,
 * hands out a one-time pairing code, then the phone pairs with it exactly as from the QR code.
 */
async function pairByTelegram(initData) {
  let reply;
  try {
    reply = await post("/api/tg-pair", { Authorization: `tma ${initData}` }, new Uint8Array(0));
  } catch (error) {
    return TeraxScreen.telegramProblem(error instanceof ApiError ? error.status : 0);
  }
  const key = TeraxScreen.telegramPairKey(new TextDecoder().decode(reply));
  if (!key) return TeraxScreen.telegramProblem(-1);
  storageSet(sessionStorage, PENDING_KEY, key);
  return pairWith(key, true);
}

/** Whether the device this phone already holds still opens a session: "open", "unpaired" or "unreachable". */
async function trySavedDevice() {
  try {
    await connect();
    return "open";
  } catch (error) {
    return error instanceof ApiError && error.unpaired ? "unpaired" : "unreachable";
  }
}

async function start() {
  const address = TeraxScreen.readAddress(location.search, location.hash);
  if (location.search || location.hash) history.replaceState(null, "", location.pathname);
  enterTelegram(address);
  if (!globalThis.crypto?.subtle || !globalThis.TeraxCrypto || !globalThis.TeraxScreen) {
    stop("This browser cannot open a secure connection. Open the link in an up-to-date browser.");
    return;
  }
  const pairingKey = takePairingKey(address.key);
  device = loadDevice();
  const saved = pairingKey && device ? await trySavedDevice() : null;
  const plan = TeraxScreen.pairingPlan(Boolean(pairingKey), Boolean(device), saved);
  if (plan === "drop") storageRemove(sessionStorage, PENDING_KEY);
  if (plan === "pair") {
    const problem = await pairWith(pairingKey, inTelegram && !address.key);
    if (problem) {
      stop(problem);
      return;
    }
  }
  // Telegram's launch data pairs this phone when it holds no device that still opens a session.
  if (address.telegram && plan !== "pair") {
    const held = device ? await trySavedDevice() : "unpaired";
    if (held === "unpaired") {
      storageRemove(localStorage, DEVICE_KEY);
      device = null;
      const problem = await pairByTelegram(address.telegram);
      if (problem) {
        stop(problem);
        return;
      }
    }
  }
  if (!device) {
    stop(inTelegram ? "Open Terax again from the Telegram bot to sign in." : "Open this page from the QR code shown in Terax.");
    return;
  }
  if (address.leaf != null) {
    prefs.view = "terminals";
    state.wantLeaf = address.leaf;
    state.wantUntil = Date.now() + 8000;
  }
  if (address.view) prefs.view = address.view;
  showView(prefs.view, false);
  renderNotifyButton();
  await refreshMac();
  renewedAt = Date.now();
  void resumeNotifications().then(() => {
    renderNotifyButton();
    nudgeNotifyButton();
  });
  void watchLoop();
  setTimeout(macLoop, prefs.view === "terminals" ? 1500 : MAC_INTERVAL_MS);
}

void start();
