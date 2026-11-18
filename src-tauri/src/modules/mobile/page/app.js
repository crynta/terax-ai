"use strict";

const DEVICE_KEY = "terax-remote-device";
const PENDING_KEY = "terax-remote-pairing";
const PREFS_KEY = "terax-remote-prefs";
const SCREEN_INTERVAL_MS = 700;
const LIST_INTERVAL_MS = 3000;
const SCREEN_LINES = 400;
const MAC_INTERVAL_MS = 2500;
const MAC_ALERT_INTERVAL_MS = 10000;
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
  plus: '<path d="M12 4V20M20 12H4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  settings: '<path d="M3 7H13M17 7H21M3 17H7M11 17H21" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M15 9C16.1046 9 17 8.10457 17 7C17 5.89543 16.1046 5 15 5C13.8954 5 13 5.89543 13 7C13 8.10457 13.8954 9 15 9Z" stroke="currentColor" stroke-width="1.5"/><path d="M9 19C10.1046 19 11 18.1046 11 17C11 15.8954 10.1046 15 9 15C7.89543 15 7 15.8954 7 17C7 18.1046 7.89543 19 9 19Z" stroke="currentColor" stroke-width="1.5"/>',
  check: '<path d="M5 14L8.5 17.5L19 6.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  refresh: '<path d="M20.4879 15C19.2524 18.4956 15.9187 21 12 21C7.02943 21 3 16.9706 3 12C3 7.02943 7.02943 3 12 3C15.7292 3 18.9286 5.26806 20.2941 8.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M15 9H18C19.4142 9 20.1213 9 20.5607 8.56066C21 8.12132 21 7.41421 21 6V3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  terminal: '<path d="M15 4H9C5.70017 4 4.05025 4 3.02513 5.02513C2 6.05025 2 7.70017 2 11V13C2 16.2998 2 17.9497 3.02513 18.9749C4.05025 20 5.70017 20 9 20H15C18.2998 20 19.9497 20 20.9749 18.9749C22 17.9497 22 16.2998 22 13V11C22 7.70017 22 6.05025 20.9749 5.02513C19.9497 4 18.2998 4 15 4Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M2.5 8H21.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M12 16H16" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M7 12L8.22654 13.0572C8.74218 13.5016 9 13.7239 9 14C9 14.2761 8.74218 14.4984 8.22654 14.9428L7 16" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  sessions: '<path d="M13.427 8.08396C12.8007 5.84272 12.3226 4 11.0004 4C9.67824 4 9.19964 5.84274 8.5731 8.08399C8.31853 8.99465 8.19125 9.44998 7.82042 9.82077C7.4496 10.1916 6.99434 10.3188 6.08381 10.5732C3.84273 11.1995 2 11.6775 2 13C2 14.3225 3.84273 14.8005 6.08381 15.4268C6.99434 15.6812 7.4496 15.8084 7.82042 16.1792C8.19125 16.55 8.31853 17.0054 8.5731 17.916C9.19964 20.1573 9.67824 22 11.0004 22C12.3226 22 12.8007 20.1573 13.427 17.916C13.6815 17.0054 13.8087 16.5501 14.1795 16.1793C14.5504 15.8085 15.0056 15.6812 15.9162 15.4268C18.1573 14.8005 20 14.3225 20 13C20 11.6775 18.1573 11.1995 15.9162 10.5732C15.0056 10.3188 14.5504 10.1915 14.1795 9.8207C13.8087 9.44986 13.6815 8.99456 13.427 8.08396Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M19.5 2.9375V4.5M19.5 4.5V6.0625M19.5 4.5H18.25M19.5 4.5H20.75M22 4.5L21.548 4.34934C20.8497 4.11658 20.5006 4.00019 20.2502 3.74981C19.9998 3.49942 19.8834 3.15027 19.6507 2.45198L19.5 2L19.3493 2.45198C19.1166 3.15027 19.0002 3.49942 18.7498 3.74981C18.4994 4.00019 18.1503 4.11658 17.452 4.34934L17 4.5L17.452 4.65066C18.1503 4.88342 18.4994 4.99981 18.7498 5.25019C19.0002 5.50058 19.1166 5.84973 19.3493 6.54802L19.5 7L19.6507 6.54802C19.8834 5.84973 19.9998 5.50058 20.2502 5.25019C20.5006 4.99981 20.8497 4.88342 21.548 4.65066L22 4.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  mac: '<path d="M20.4999 16.5V8.5C20.4999 6.14298 20.4999 4.96447 19.7676 4.23223C19.0354 3.5 17.8569 3.5 15.4999 3.5H8.49988C6.14286 3.5 4.96434 3.5 4.23211 4.23223C3.49988 4.96447 3.49988 6.14298 3.49988 8.5V16.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M21.9841 20.5H2.01567C1.63273 20.5 1.38367 20.1088 1.55493 19.7764L3.49988 16.5H20.4999L22.4448 19.7764C22.6161 20.1088 22.367 20.5 21.9841 20.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  claude: '<path d="M13 12L18.5 5M7.63965 3L12.5 12L13.6865 3M4.48381 6.71679L11.9872 12M3 12L11.9872 12.473M12.2244 13.177L7 20M4.84194 16.8682L11.2824 12.9758M11.5 21L12.665 13.177M21 14L13.1846 12.668M21 10.5788L13 12.3223M16.779 19.646L12.8876 13.3772M19.3566 18.207L13.313 12.9893" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  codex: '<path d="M11.7453 14.85L6.90436 12V7C6.90436 4.79086 8.72949 3 10.9809 3C12.3782 3 13.6113 3.6898 14.3458 4.74128" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.59961 19.1791C10.3266 20.2757 11.5866 21.0008 13.0192 21.0008C15.2707 21.0008 17.0958 19.21 17.0958 17.0008V12.0008L12.1612 9.0957" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9.45166 13.5L9.45123 7.66938L13.8642 5.16938C15.814 4.06481 18.3072 4.72031 19.4329 6.63348C20.1593 7.86806 20.1388 9.32466 19.5089 10.4995" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M4.48963 13.4993C3.8595 14.6742 3.83887 16.131 4.56539 17.3657C5.6911 19.2789 8.18428 19.9344 10.1341 18.8298L14.5471 16.3298L14.643 10.7344" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M17.0959 17.6309C18.4415 17.5734 19.7295 16.8634 20.4529 15.634C21.5786 13.7209 20.9106 11.2745 18.9608 10.1699L14.5478 7.66992L9.48907 10.4255" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M6.90454 6.36938C5.55865 6.42662 4.27032 7.13672 3.54684 8.3663C2.42113 10.2795 3.08917 12.7258 5.03896 13.8304L9.45196 16.3304L14.5 13.5807" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  cursor: '<path d="M2.79289 21.2071C3.08579 21.5 3.55719 21.5 4.5 21.5H14.5C15.4428 21.5 15.9142 21.5 16.2071 21.2071M2.79289 21.2071C2.5 20.9142 2.5 20.4428 2.5 19.5V9.5C2.5 8.55719 2.5 8.08579 2.79289 7.79289M2.79289 21.2071L8.79289 15.2071M16.2071 21.2071C16.5 20.9142 16.5 20.4428 16.5 19.5V9.5C16.5 8.55719 16.5 8.08579 16.2071 7.79289M16.2071 21.2071L21.2071 16.2071C21.5 15.9142 21.5 15.4428 21.5 14.5V4.5C21.5 3.55719 21.5 3.08579 21.2071 2.79289M16.2071 7.79289C15.9142 7.5 15.4428 7.5 14.5 7.5H4.5C3.55719 7.5 3.08579 7.5 2.79289 7.79289M16.2071 7.79289L21.2071 2.79289M2.79289 7.79289L7.79289 2.79289C8.08579 2.5 8.55719 2.5 9.5 2.5H19.5C20.4428 2.5 20.9142 2.5 21.2071 2.79289M8.79289 15.2071C9.08579 15.5 9.55719 15.5 10.5 15.5H14M8.79289 15.2071C8.5 14.9142 8.5 14.4428 8.5 13.5V10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  antigravity: '<path d="M3 12C7.97056 12 12 7.97056 12 3C12 7.97056 16.0294 12 21 12C16.0294 12 12 16.0294 12 21C12 16.0294 7.97056 12 3 12Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  agent: '<path d="M18.4737 15.5215C18.4795 15.4928 18.5205 15.4928 18.5263 15.5215C18.8302 17.0081 19.9919 18.1698 21.4785 18.4737C21.5072 18.4795 21.5072 18.5205 21.4785 18.5263C19.9919 18.8302 18.8302 19.9919 18.5263 21.4785C18.5205 21.5072 18.4795 21.5072 18.4737 21.4785C18.1698 19.9919 17.0081 18.8302 15.5215 18.5263C15.4928 18.5205 15.4928 18.4795 15.5215 18.4737C17.0081 18.1698 18.1698 17.0081 18.4737 15.5215Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M3 7.5H20" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M12.5 20.5H10.5C6.72876 20.5 4.84315 20.5 3.67157 19.3284C2.5 18.1569 2.5 16.2712 2.5 12.5V10.5C2.5 6.72876 2.5 4.84315 3.67157 3.67157C4.84315 2.5 6.72876 2.5 10.5 2.5H12.5C16.2712 2.5 18.1569 2.5 19.3284 3.67157C20.5 4.84315 20.5 6.72876 20.5 10.5V12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  awake: '<path d="M18.2505 10.5H19.6403C21.4918 10.5 22.0421 10.7655 21.9975 12.0838C21.9237 14.2674 20.939 16.8047 17 17.5" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M5.94627 20.6145C2.57185 18.02 2.07468 14.3401 2.00143 10.5001C1.96979 8.8413 2.45126 8.5 4.65919 8.5H15.3408C17.5487 8.5 18.0302 8.8413 17.9986 10.5001C17.9253 14.3401 17.4281 18.02 14.0537 20.6145C13.0934 21.3528 12.2831 21.5 10.9194 21.5H9.08064C7.71686 21.5 6.90658 21.3528 5.94627 20.6145Z" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/><path d="M11.3089 2.5C10.7622 2.83861 10.0012 4 10.0012 5.5M7.53971 4C7.53971 4 7 4.5 7 5.5M14.0012 4C13.7279 4.1693 13.5 5 13.5 5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  lid: '<path d="M1.99609 17.8182C1.99609 17.7549 1.99609 17.7232 1.998 17.6965C2.02461 17.3245 2.32056 17.0285 2.69259 17.0019C2.71931 17 2.75096 17 2.81428 17H21.1779C21.2412 17 21.2729 17 21.2996 17.0019C21.6716 17.0285 21.9676 17.3245 21.9942 17.6965C21.9961 17.7232 21.9961 17.7549 21.9961 17.8182C21.9961 17.987 21.9961 18.0714 21.991 18.1427C21.92 19.1348 21.1309 19.9239 20.1388 19.9949C20.0675 20 19.9831 20 19.8143 20H4.17791C4.00908 20 3.92466 20 3.85342 19.9949C2.86133 19.9239 2.07214 19.1348 2.00119 18.1427C1.99609 18.0714 1.99609 17.987 1.99609 17.8182Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/><path d="M3.49609 17V10C3.49609 7.17157 3.49609 5.75736 4.37477 4.87868C5.25345 4 6.66767 4 9.49609 4H14.4961C17.3245 4 18.7387 4 19.6174 4.87868C20.4961 5.75736 20.4961 7.17157 20.4961 10V17" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  lowPower: '<path d="M7.64584 15.7108C7.23279 14.8966 7 13.9755 7 13C7 9.78484 9.5 7.5 13 7C17.0817 6.4169 18.8333 4.16667 20 3C23.5 16 17 19 13 19C11.9071 19 10.8825 18.7078 10 18.1973" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M3 21C3.5 18 5.45791 16.1355 10 15C13.2167 14.1958 15.4634 12.1791 17 10.0549" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  vpn: '<path d="M18.7088 3.49534C16.8165 2.55382 14.5009 2 12 2C9.4991 2 7.1835 2.55382 5.29116 3.49534C4.36318 3.95706 3.89919 4.18792 3.4496 4.91378C3 5.63965 3 6.34248 3 7.74814V11.2371C3 16.9205 7.54236 20.0804 10.173 21.4338C10.9067 21.8113 11.2735 22 12 22C12.7265 22 13.0933 21.8113 13.8269 21.4338C16.4576 20.0804 21 16.9205 21 11.2371L21 7.74814C21 6.34249 21 5.63966 20.5504 4.91378C20.1008 4.18791 19.6368 3.95706 18.7088 3.49534Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  spoof: '<path d="M8.62814 12.6736H8.16918C6.68545 12.6736 5.94358 12.6736 5.62736 12.1844C5.31114 11.6953 5.61244 11.0138 6.21504 9.65083L8.02668 5.55323C8.57457 4.314 8.84852 3.69438 9.37997 3.34719C9.91142 3 10.5859 3 11.935 3H14.0244C15.6632 3 16.4826 3 16.7916 3.53535C17.1007 4.0707 16.6942 4.78588 15.8811 6.21623L14.8092 8.10188C14.405 8.81295 14.2029 9.16849 14.2057 9.45952C14.2094 9.83775 14.4105 10.1862 14.7354 10.377C14.9854 10.5239 15.3927 10.5239 16.2074 10.5239C17.2373 10.5239 17.7523 10.5239 18.0205 10.7022C18.3689 10.9338 18.5513 11.3482 18.4874 11.7632C18.4382 12.0826 18.0918 12.4656 17.399 13.2317L11.8639 19.3523C10.7767 20.5545 10.2331 21.1556 9.86807 20.9654C9.50303 20.7751 9.67833 19.9822 10.0289 18.3962L10.7157 15.2896C10.9826 14.082 11.1161 13.4782 10.7951 13.0759C10.4741 12.6736 9.85877 12.6736 8.62814 12.6736Z" stroke="currentColor" stroke-linejoin="round" stroke-width="1.5"/>',
  sleepDone: '<path d="M21.5 14.0784C20.3003 14.7189 18.9301 15.0821 17.4751 15.0821C12.7491 15.0821 8.91792 11.2511 8.91792 6.52506C8.91792 5.07005 9.28105 3.69993 9.92163 2.50024C5.66765 3.44918 2.5 7.24825 2.5 11.7894C2.5 17.0466 6.76204 21.3087 12.0192 21.3087C16.5611 21.3087 20.36 18.1414 21.5 14.0784Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M14 3H18L14 7H18" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  wakeDone: '<path fill="currentColor" fill-rule="evenodd" transform="scale(0.046875)" d="M312.61 70.10 C316.05 66.62 319.30 62.89 323.52 60.28 C347.12 45.62 376.31 50.04 397.06 67.65 C403.40 73.04 410.27 79.67 413.22 87.64 C418.22 101.15 420.37 115.02 420.16 129.45 C420.10 133.52 419.73 137.51 419.39 141.56 C419.31 142.57 418.99 143.58 418.97 144.59 C418.96 144.96 419.22 145.29 419.24 145.65 C421.38 142.51 423.49 139.09 424.82 135.50 C425.63 133.30 426.20 130.97 427.12 128.84 C427.28 128.99 427.54 129.00 427.72 129.13 C429.43 130.38 432.63 137.58 433.54 139.74 C442.49 160.90 441.79 187.88 443.25 210.62 C443.98 221.93 445.49 233.22 445.73 244.55 C446.09 261.67 443.32 280.23 451.34 296.06 C451.53 293.64 450.92 291.24 450.63 288.77 C450.45 287.17 450.40 285.54 450.23 283.93 C449.58 277.99 450.12 271.49 451.34 265.67 C451.49 265.88 451.77 265.95 451.95 266.13 C452.40 266.59 453.89 271.31 454.37 272.34 C456.38 276.60 458.61 280.77 460.39 285.14 C462.80 291.02 465.60 296.75 467.85 302.71 C478.20 330.15 489.40 371.58 467.26 396.00 C457.34 406.94 442.58 411.93 429.54 418.06 C421.50 421.84 413.88 426.45 405.91 430.29 C402.77 431.80 399.90 433.97 396.82 435.54 C388.50 439.78 380.61 444.95 372.59 449.76 C355.48 460.02 343.40 470.54 321.70 466.65 C316.48 465.71 312.04 463.23 307.16 461.38 C302.51 459.62 297.96 457.39 293.23 455.87 C285.93 453.51 278.76 450.78 271.42 448.55 C268.37 447.62 265.36 446.57 262.33 445.62 C260.52 445.05 258.69 444.57 256.88 443.97 C256.50 443.85 256.35 443.44 256.06 443.26 C256.75 439.01 257.46 434.88 256.84 430.54 C254.47 413.91 240.10 403.82 225.38 398.65 C219.81 396.70 213.24 394.88 207.34 395.40 C210.27 396.31 213.30 397.08 216.29 397.81 C219.58 398.61 222.85 400.12 225.98 401.37 C229.24 402.67 232.06 404.66 235.07 406.40 C237.55 407.83 239.70 409.81 241.73 411.81 C249.81 419.74 251.76 429.97 247.79 440.47 C247.58 440.45 247.40 440.68 247.19 440.69 C245.88 440.80 239.74 438.18 238.10 437.62 C227.55 433.98 216.75 429.69 207.20 423.84 C201.45 420.31 194.89 416.97 192.06 410.42 C187.54 399.97 191.49 387.44 197.56 378.44 C198.07 377.68 199.75 374.83 200.54 374.62 C202.06 374.20 204.93 374.80 206.60 374.92 C210.42 375.21 214.27 375.40 218.11 375.61 C229.77 376.27 241.59 376.70 253.24 375.60 C261.74 374.81 270.10 373.14 278.08 370.19 C281.43 368.96 284.52 367.19 287.77 365.79 C289.11 365.22 290.51 363.56 292.02 363.47 C293.53 363.37 295.40 364.39 296.86 364.73 C300.90 365.69 304.98 366.59 308.98 367.67 C310.74 368.15 312.64 368.30 314.43 368.62 C319.65 369.57 324.91 370.17 330.18 370.73 C354.91 373.38 388.47 370.58 407.12 352.17 C410.70 348.64 413.92 344.38 415.77 339.66 C418.14 333.61 418.70 327.25 419.62 320.88 C421.14 310.24 422.37 299.50 423.17 288.77 C423.65 282.31 424.32 275.86 424.80 269.39 C426.18 250.87 426.39 232.21 426.31 213.65 C426.28 208.40 426.19 203.15 426.09 197.90 C426.05 195.56 426.24 192.94 425.80 190.63 C425.73 190.31 425.38 190.09 425.29 189.77 C422.23 196.49 422.43 205.72 421.89 213.05 C421.75 215.00 421.75 219.42 421.05 221.06 C420.91 221.40 420.60 221.66 420.45 222.00 C417.86 212.76 415.82 203.40 412.81 194.27 C411.40 189.98 409.84 185.52 407.12 181.88 C407.12 182.02 406.84 182.02 406.80 182.15 C406.50 183.04 409.28 192.50 409.59 194.27 C411.00 202.31 412.42 210.36 413.23 218.50 C415.74 243.70 414.82 269.16 411.47 294.23 C410.25 303.38 409.14 312.93 405.47 321.49 C403.44 326.21 399.52 330.53 395.61 333.78 C388.58 339.63 380.72 344.80 371.98 347.69 C367.97 349.02 363.53 349.46 359.70 351.17 C369.35 351.99 378.68 350.22 387.73 346.95 C389.33 346.38 396.78 342.39 397.43 342.35 C397.64 342.34 397.82 342.64 398.03 342.59 C392.01 355.59 377.03 358.80 364.11 360.15 C352.42 361.38 340.53 359.74 328.97 358.16 C324.08 357.49 319.02 356.81 314.43 354.93 C311.96 353.92 309.31 352.08 307.65 349.96 C304.67 346.17 303.11 341.90 302.13 337.24 C300.93 331.55 301.41 325.45 301.39 319.67 C301.36 309.58 301.44 299.47 301.27 289.38 C300.70 256.47 300.11 223.55 299.71 190.63 C299.63 183.77 299.55 176.90 299.41 170.03 C299.33 165.97 299.63 161.63 298.68 157.70 C294.86 185.11 291.53 212.63 289.98 240.31 C289.29 252.79 288.70 265.37 288.83 277.87 C288.89 283.93 288.91 289.99 289.09 296.04 C289.34 304.16 290.82 318.33 287.17 325.56 C279.55 340.67 261.48 349.65 245.65 352.99 C248.81 354.38 243.48 352.62 246.39 353.60 C247.49 353.97 249.06 353.72 250.21 353.72 C258.91 353.72 267.16 351.02 275.05 347.63 C276.98 346.80 281.47 343.58 282.93 343.26 C283.16 343.20 283.41 343.36 283.64 343.30 C276.28 358.80 252.95 367.37 236.89 367.91 C229.05 368.17 221.44 367.28 213.87 365.43 C211.50 364.85 208.75 364.50 206.61 363.29 C205.71 362.78 204.80 361.51 204.17 360.71 C201.53 357.39 199.66 353.57 198.95 349.36 C197.77 342.41 197.88 335.18 197.55 328.15 C197.10 318.45 196.46 308.76 195.85 299.07 C194.22 273.59 191.74 248.18 189.57 222.74 C188.65 212.03 187.57 201.33 186.58 190.63 C186.03 184.58 185.73 178.49 184.79 172.48 C183.97 177.44 184.15 182.58 184.11 187.60 C184.04 195.88 184.12 204.16 184.29 212.44 C184.88 241.53 186.48 270.60 186.88 299.68 C186.98 306.75 187.10 313.81 187.10 320.88 C187.10 325.94 187.22 331.04 186.28 336.03 C185.40 340.75 183.55 344.95 180.63 348.75 C175.15 355.87 162.96 361.78 154.50 364.04 C151.04 364.96 147.12 364.89 143.90 366.32 C155.18 367.73 163.39 366.40 173.88 362.28 C176.38 361.30 178.80 359.96 181.15 358.67 C182.07 358.17 183.16 357.12 184.18 356.89 C184.38 356.85 184.59 357.03 184.79 356.97 C184.05 363.08 180.08 367.42 174.92 370.56 C159.23 380.11 129.32 376.76 116.33 363.57 C115.00 362.23 111.76 358.41 111.40 356.63 C110.83 353.88 111.16 349.84 111.03 346.93 C110.62 337.44 110.33 327.95 109.89 318.46 C108.43 287.17 107.65 255.84 106.01 224.56 C105.53 215.48 105.31 206.38 104.93 197.30 C104.77 193.41 104.84 189.44 104.21 185.61 C103.17 187.70 102.97 190.12 102.64 192.45 C101.98 197.30 101.27 202.11 100.78 206.99 C97.16 243.02 97.90 279.27 98.48 315.43 C98.56 320.51 98.61 325.60 98.76 330.68 C98.94 336.50 99.82 343.19 97.68 348.75 C95.32 354.87 89.34 359.25 84.03 362.68 C84.31 362.68 84.55 362.97 84.83 362.96 C85.84 362.93 86.94 362.24 87.86 361.85 C89.97 360.96 91.97 359.95 93.91 358.71 C95.36 357.79 96.64 356.20 98.15 355.45 C98.34 355.36 98.58 355.48 98.76 355.39 C99.10 362.99 95.35 369.04 87.25 369.47 C84.42 369.62 81.60 369.05 78.77 369.05 C75.52 369.04 72.33 369.70 69.08 369.56 C56.42 369.04 47.59 362.37 41.81 351.44 C38.51 345.19 36.69 338.12 35.45 331.18 C31.43 308.79 32.86 285.99 32.60 263.33 C32.39 244.33 31.73 225.39 32.33 206.38 C32.85 190.25 34.04 173.86 39.31 158.52 C44.65 142.98 60.53 126.75 76.35 121.96 C85.61 119.15 96.29 118.43 104.08 125.20 C105.91 126.80 107.29 129.03 108.69 130.66 C108.79 130.41 109.16 130.31 109.22 130.05 C109.49 128.88 109.47 127.61 109.62 126.42 C109.90 124.19 110.35 121.94 110.84 119.75 C112.29 113.26 114.94 107.44 118.01 101.58 C120.00 97.79 123.04 94.23 126.02 91.20 C141.59 75.35 166.84 69.19 187.21 79.10 C190.05 80.48 193.16 82.74 195.14 85.22 C196.33 86.72 197.43 88.29 198.72 89.65 C200.19 87.26 201.23 84.59 202.71 82.19 C207.54 74.41 212.63 67.33 219.32 61.00 C242.47 39.12 278.48 39.95 302.92 59.02 C306.92 62.14 309.45 66.37 312.61 70.10 Z M385.06 426.90 C385.16 426.88 385.21 427.07 385.31 427.07 C386.36 427.07 392.46 422.69 393.79 421.86 C399.40 418.40 404.92 414.69 410.76 411.62 C416.71 408.50 422.69 405.10 428.93 402.57 C432.90 400.96 437.63 399.28 441.05 397.17 C437.36 397.57 433.74 398.93 430.14 400.03 C419.97 403.15 410.37 407.53 401.67 413.69 C398.98 415.60 396.45 417.73 393.79 419.67 C390.78 421.86 387.68 424.29 385.06 426.90 Z M278.08 61.34 C278.99 62.72 280.52 63.95 281.72 65.27 C283.70 67.47 285.78 69.91 287.24 72.50 C293.86 84.31 295.50 95.99 294.55 109.45 C294.23 113.94 293.21 118.53 293.23 122.94 C298.90 106.41 303.58 81.64 289.78 67.65 C287.94 65.78 281.25 61.10 278.69 61.15 C278.48 61.15 278.29 61.36 278.08 61.34 Z M173.62 85.83 C175.49 88.63 178.27 90.85 180.21 93.70 C186.66 103.19 188.80 114.46 188.38 125.81 C188.20 130.49 187.05 135.32 187.21 139.92 C189.22 136.11 190.11 131.28 190.76 127.02 C192.75 113.96 193.14 97.73 181.15 89.15 C178.86 87.50 176.32 86.13 173.62 85.83 Z M332.68 414.78 C344.41 422.55 349.20 430.54 348.48 445.07 C348.33 448.07 347.31 451.18 347.44 454.16 C347.45 454.48 347.72 454.74 347.75 455.06 C353.29 443.12 352.87 427.74 341.92 419.02 C339.25 416.89 335.99 415.16 332.68 414.78 Z M90.50 132.47 C96.30 138.75 98.62 145.07 98.52 153.68 C98.48 156.36 97.98 159.02 98.15 161.64 C100.75 153.66 102.72 142.24 96.24 135.50 C95.30 134.52 92.32 131.97 90.89 132.22 C90.73 132.24 90.66 132.48 90.50 132.47 Z M330.18 436.82 C327.61 441.06 326.38 446.43 330.03 450.53 C330.24 450.77 331.04 451.92 331.39 451.92 C331.50 451.92 331.57 451.69 331.67 451.74 C329.57 448.20 328.52 445.00 329.46 440.83 C329.67 439.90 330.42 438.75 330.40 437.81 C330.39 437.47 330.15 437.15 330.18 436.82 Z"/>',
  bell: '<path d="M2.52992 14.7696C2.31727 16.1636 3.268 17.1312 4.43205 17.6134C8.89481 19.4622 15.1052 19.4622 19.5679 17.6134C20.732 17.1312 21.6827 16.1636 21.4701 14.7696C21.3394 13.9129 20.6932 13.1995 20.2144 12.5029C19.5873 11.5793 19.525 10.5718 19.5249 9.5C19.5249 5.35786 16.1559 2 12 2C7.84413 2 4.47513 5.35786 4.47513 9.5C4.47503 10.5718 4.41272 11.5793 3.78561 12.5029C3.30684 13.1995 2.66061 13.9129 2.52992 14.7696Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9 21C9.79613 21.6219 10.8475 22 12 22C13.1525 22 14.2039 21.6219 15 21" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  bellOff: '<path d="M2.52992 14.7696C2.31727 16.1636 3.268 17.1312 4.43205 17.6134C8.89481 19.4622 15.1052 19.4622 19.5679 17.6134C20.732 17.1312 21.6827 16.1636 21.4701 14.7696C21.3394 13.9129 20.6932 13.1995 20.2144 12.5029C19.5873 11.5793 19.525 10.5718 19.5249 9.5C19.5249 5.35786 16.1559 2 12 2C7.84413 2 4.47513 5.35786 4.47513 9.5C4.47503 10.5718 4.41272 11.5793 3.78561 12.5029C3.30684 13.1995 2.66061 13.9129 2.52992 14.7696Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M9 21C9.79613 21.6219 10.8475 22 12 22C13.1525 22 14.2039 21.6219 15 21" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/><path d="M3 3L21 21" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
  rest: '<path d="M21.5 14.0784C20.3003 14.7189 18.9301 15.0821 17.4751 15.0821C12.7491 15.0821 8.91792 11.2509 8.91792 6.52485C8.91792 5.06986 9.28105 3.69968 9.92163 2.5C5.66765 3.49698 2.5 7.31513 2.5 11.8731C2.5 17.1899 6.8101 21.5 12.1269 21.5C16.6849 21.5 20.503 18.3324 21.5 14.0784Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.5"/>',
  folder: '<path d="M8 7H16.75C18.8567 7 19.91 7 20.6667 7.50559C20.9943 7.72447 21.2755 8.00572 21.4944 8.33329C22 9.08996 22 10.1433 22 12.25C22 15.7612 22 17.5167 21.1573 18.7779C20.7926 19.3238 20.3238 19.7926 19.7779 20.1573C18.5167 21 16.7612 21 13.25 21H12C7.28595 21 4.92893 21 3.46447 19.5355C2 18.0711 2 15.714 2 11V7.94427C2 6.1278 2 5.21956 2.38032 4.53806C2.65142 4.05227 3.05227 3.65142 3.53806 3.38032C4.21956 3 5.1278 3 6.94427 3C8.10802 3 8.6899 3 9.19926 3.19101C10.3622 3.62712 10.8418 4.68358 11.3666 5.73313L12 7" stroke="currentColor" stroke-linecap="round" stroke-width="1.5"/>',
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
  toast: $("toast"),
  linkDot: $("link-dot"),
  wrapToggle: $("wrap"),
  views: document.querySelectorAll("[data-view]"),
  sessionsCount: $("sessions-count"),
  sessionFilters: $("session-filters"),
  sessionGroups: $("session-groups"),
  sessionsEmpty: $("sessions-empty"),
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
  copy: $("copy"),
  settings: $("settings"),
  settingsOpen: $("settings-open"),
  settingsClose: $("settings-close"),
  fontLabel: $("font-label"),
  colorToggle: $("color-toggle"),
  notifyToggle: $("notify-toggle"),
  notifyButton: $("notify-button"),
  notifySub: $("notify-sub"),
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
function takePairingKey() {
  const match = /(?:^|[#&])k=([0-9a-f]{64})(?:&|$)/.exec(location.hash);
  if (location.hash) history.replaceState(null, "", location.pathname);
  if (match) storageSet(sessionStorage, PENDING_KEY, match[1]);
  return storageGet(sessionStorage, PENDING_KEY);
}

function loadDevice() {
  try {
    const saved = JSON.parse(storageGet(localStorage, DEVICE_KEY) || "null");
    if (saved && /^[0-9a-f]{32}$/.test(saved.id) && /^[0-9a-f]{64}$/.test(saved.secret)) return saved;
  } catch {}
  return null;
}
function loadPrefs() {
  const defaults = { fontSize: 0, wrap: false, view: "terminals", color: true, notify: false, keys: false };
  try {
    const saved = JSON.parse(storageGet(localStorage, PREFS_KEY) || "{}");
    return {
      fontSize: Number.isFinite(saved.fontSize) ? saved.fontSize : 0,
      wrap: saved.wrap === true,
      view: VIEWS.includes(saved.view) ? saved.view : "terminals",
      color: saved.color !== false,
      notify: saved.notify === true,
      keys: saved.keys === true,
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
  mac: null,
  macBusy: false,
  restPending: null,
  macOff: false,
  sessionFilter: "all",
  refreshing: false,
  refreshedAt: 0,
  // MenuTools' Wake-me-when-done alarm, rung here while the page is open.
  ringer: null,
};

class ApiError extends Error {
  constructor(status, message, unpaired = false) {
    super(message);
    this.status = status;
    this.unpaired = unpaired;
  }
}

async function post(path, headers, body) {
  const response = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream", ...headers },
    body,
    cache: "no-store",
  });
  if (!response.ok) {
    const text = await response.text().catch(() => "");
    throw new ApiError(response.status, text || response.statusText);
  }
  return new Uint8Array(await response.arrayBuffer());
}

let device = null;
let sessionPromise = null;

function connect() {
  if (!sessionPromise) {
    const current = (async () => {
      let opened;
      try {
        opened = await TeraxCrypto.openSession(device.id, TeraxCrypto.unhex(device.secret), (body) =>
          post("/api/session", { "X-Terax-Device": device.id }, body),
        );
      } catch (error) {
        // Only Terax refusing the device itself means this phone is unpaired.
        if (error instanceof ApiError && error.status === 401) throw new ApiError(401, error.message, true);
        throw error;
      }
      return TeraxCrypto.session(opened.id, opened.secret);
    })();
    sessionPromise = current;
    current.catch(() => {
      if (sessionPromise === current) sessionPromise = null;
    });
  }
  return sessionPromise;
}

// Every request and reply is sealed with the session key. A session Terax no
// longer knows is reopened once from the device secret.
async function api(method, params, retried = false) {
  const current = connect();
  const session = await current;
  const { counter, body } = await session.seal({ m: method, p: params ?? {} });
  let sealed;
  try {
    sealed = await post("/api/rpc", { "X-Terax-Session": session.id }, body);
  } catch (error) {
    if (error instanceof ApiError && error.status === 401) {
      if (sessionPromise === current) sessionPromise = null;
      if (!retried) return api(method, params, true);
    }
    throw error;
  }
  const reply = await session.open(counter, sealed);
  if (!reply.ok) throw new ApiError(reply.status || 400, reply.error || "Request failed");
  return reply.result;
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
    stop("This phone is no longer paired with Terax. Open Phone access in Terax and scan the QR code again.");
    return;
  }
  setLink(false);
}

function preferredIn(terminals) {
  return (
    terminals.find((terminal) => terminal.agentStatus === "waiting") ||
    terminals.find((terminal) => terminal.active) ||
    terminals[0] ||
    null
  );
}

const VIEW_TITLES = { sessions: "Sessions", mac: "This Mac" };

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

/** Every terminal by space, with close on each and a new one per space. */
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
      for (const terminal of group.terminals) {
        const row = el("div", terminal.leaf === state.leaf ? "switcher-item selected" : "switcher-item");
        const pick = el("button", "switcher-pick");
        pick.type = "button";
        pick.append(el("span", `dot ${terminal.agentStatus || ""}`), el("span", "label", terminalName(terminal)));
        if (terminal.cold) pick.append(el("span", "switcher-note", "asleep"));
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
        section.append(row);
      }
      if (group.terminals.length === 0) section.append(el("p", "switcher-empty", "No terminals"));
      return section;
    }),
    legend(),
  );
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
  if (prefs.view !== "terminals") void refreshList(true).then(renderSwitcher);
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
  state.stickToBottom = true;
  els.screen.textContent = "";
  renderChoices(null);
  renderTabs();
  void refreshScreen();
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
  void refreshList();
  setTimeout(() => void refreshList(), 600);
}

async function refreshList(anyView = false) {
  if (prefs.view !== "terminals" && !anyView) return;
  try {
    const result = await api("list");
    setLink(true);
    state.terminals = result.terminals || [];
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
      els.screen.textContent = "";
      renderChoices(null);
    }
    renderTabs();
    if (state.leaf === null) showEmpty("No terminals are open in Terax.");
  } catch (error) {
    handleError(error);
  }
}

const MIN_FONT = 5;
const MAX_FONT = 22;

function applyFont() {
  const width = els.wrap.clientWidth - 20;
  const fitted = Math.max(6, Math.min(14, width / (state.cols * 0.61)));
  const size = prefs.fontSize > 0 ? prefs.fontSize : fitted;
  els.screen.style.fontSize = `${size.toFixed(2)}px`;
  els.screen.classList.toggle("wrap", prefs.wrap);
  els.screen.classList.toggle("color", prefs.color);
  els.wrapToggle.setAttribute("aria-pressed", String(prefs.wrap));
  els.fontLabel.textContent = prefs.fontSize > 0 ? `${size.toFixed(1)} px` : "Fits the width";
}

function currentFont() {
  return parseFloat(els.screen.style.fontSize) || 11;
}

/** One element per line, so a line can be tinted and the visible part found for copying. */
function renderScreenText(text) {
  const lines = text.split("\n");
  const kinds = prefs.color ? TeraxScreen.lineKinds(lines) : null;
  const fragment = document.createDocumentFragment();
  lines.forEach((line, index) => {
    const node = document.createElement("span");
    node.className = kinds?.[index] ? `ln hl-${kinds[index]}` : "ln";
    node.textContent = index < lines.length - 1 ? `${line}\n` : line;
    fragment.append(node);
  });
  els.screen.replaceChildren(fragment);
}

function renderChoices(found) {
  state.choices = found;
  if (!found) {
    els.choices.hidden = true;
    els.choices.replaceChildren();
    return;
  }
  els.choices.replaceChildren(
    ...found.options.map((option, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "choice";
      if (index === found.selected) button.classList.add("selected");
      if (option.checked) button.classList.add("checked");
      if (option.checked !== null) button.setAttribute("aria-pressed", String(option.checked));
      const badge = document.createElement("span");
      badge.className = "choice-number";
      badge.textContent = option.checked ? "\u2713" : option.number === null ? "\u2192" : String(option.number);
      const text = document.createElement("span");
      text.className = "choice-text";
      const label = document.createElement("span");
      label.className = "choice-label";
      label.textContent = option.typed ? "Type an answer" : option.label;
      text.append(label);
      if (option.detail) {
        const detail = document.createElement("span");
        detail.className = "choice-detail";
        detail.textContent = option.detail;
        text.append(detail);
      }
      button.append(badge, text);
      button.addEventListener("click", () => void answer(index));
      return button;
    }),
  );
  els.choices.hidden = false;
}

/**
 * Moves the agent's selection with arrow keys and confirms, as a person would. The free-text row
 * only takes the pointer: the answer is typed in the input below and sent with Enter.
 */
async function answer(index) {
  const found = state.choices;
  const leaf = state.leaf;
  if (!found) return;
  const typed = found.options[index].typed;
  // Focus inside the tap itself, or iOS will not open the keyboard.
  if (typed) {
    els.input.placeholder = "Your answer";
    els.input.focus();
  }
  renderChoices(null);
  for (const key of TeraxScreen.keysFor(found.selected, index, !typed)) {
    if (!(await send("key", { key }, leaf))) return;
  }
}

function nearBottom() {
  const el = els.wrap;
  return el.scrollHeight - el.scrollTop - el.clientHeight < 48;
}

async function refreshScreen() {
  if (state.stopped || state.leaf === null || document.hidden || prefs.view !== "terminals") return;
  const leaf = state.leaf;
  try {
    const result = await api("screen", { leaf, lines: SCREEN_LINES, since: state.hash });
    setLink(true);
    if (leaf !== state.leaf || result.unchanged) return;
    if (result.starting) {
      state.hash = null;
      showEmpty("Starting terminal");
      return;
    }
    state.hash = result.hash;
    if (result.cols) {
      state.liveCols = result.cols;
      if (state.fitLeaf !== leaf) {
        state.fitLeaf = leaf;
        state.cols = result.cols;
        applyFont();
      }
    }
    els.empty.hidden = true;
    els.screen.hidden = false;
    state.text = result.text;
    renderScreenText(result.text);
    renderChoices(TeraxScreen.choices(result.text));
    if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
  } catch (error) {
    handleError(error);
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
function send(method, params, leaf = state.leaf) {
  return queued(() => sendNow(method, params, leaf));
}

async function sendNow(method, params, leaf) {
  if (leaf === null) return false;
  try {
    await api(method, { leaf, ...params });
    if (leaf !== state.leaf) return true;
    state.stickToBottom = true;
    setTimeout(refreshScreen, 120);
    return true;
  } catch (error) {
    handleError(error);
    toast(error.message || "Could not send", true);
    return false;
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

els.form.addEventListener("submit", async (event) => {
  event.preventDefault();
  const text = els.input.value;
  if (await send("send", { text, enter: true })) {
    els.input.value = "";
    els.input.placeholder = "Reply or command";
    autosize();
  }
});

els.input.addEventListener("input", autosize);
els.input.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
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
          void send("key", { key }).finally(() => {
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
    void send("key", { key });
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

// Two fingers on the terminal zoom its text; the page itself never zooms.
let pinch = null;
function fingerDistance(touches) {
  return Math.hypot(touches[0].clientX - touches[1].clientX, touches[0].clientY - touches[1].clientY);
}
els.wrap.addEventListener(
  "touchstart",
  (event) => {
    if (event.touches.length === 2) pinch = { distance: fingerDistance(event.touches) || 1, size: currentFont() };
  },
  { passive: true },
);
els.wrap.addEventListener(
  "touchmove",
  (event) => {
    if (!pinch || event.touches.length !== 2) return;
    event.preventDefault();
    const size = (pinch.size * fingerDistance(event.touches)) / pinch.distance;
    prefs.fontSize = Math.round(Math.min(MAX_FONT, Math.max(MIN_FONT, size)) * 2) / 2;
    applyFont();
  },
  { passive: false },
);
els.wrap.addEventListener("touchend", (event) => {
  if (pinch && event.touches.length < 2) {
    pinch = null;
    savePrefs();
  }
});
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

async function openTerminal(space, launcher) {
  try {
    const result = await api("open", { space, launcher });
    toast(launcher ? "Starting the agent" : "New terminal");
    openLeaf(result.leaf);
  } catch (error) {
    handleError(error);
    toast(error.message || "Could not open a terminal", true);
  }
}

function openNewSheet(spaceId, spaceName) {
  openSheet(`New in ${spaceName}`, [
    ["Shell", () => void openTerminal(spaceId, null)],
    ...state.launchers.map((launcher) => [launcher.label, () => void openTerminal(spaceId, launcher.id)]),
  ]);
}

function renderKeys() {
  els.pad.hidden = !prefs.keys;
  els.keysToggle.setAttribute("aria-pressed", String(prefs.keys));
}

els.keysToggle.addEventListener("click", () => {
  prefs.keys = !prefs.keys;
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderKeys();
});

// Buttons in the dock keep the text box focused, so the phone keyboard stays up between taps.
document.querySelector(".dock").addEventListener("pointerdown", (event) => {
  if (document.activeElement === els.input && event.target.closest("button")) event.preventDefault();
});

els.paste.addEventListener("click", async () => {
  try {
    const text = await navigator.clipboard.readText();
    const { selectionStart, selectionEnd, value } = els.input;
    els.input.value = value.slice(0, selectionStart) + text + value.slice(selectionEnd);
    els.input.selectionStart = els.input.selectionEnd = selectionStart + text.length;
    autosize();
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
  if (state.stickToBottom) els.wrap.scrollTop = els.wrap.scrollHeight;
}
window.visualViewport?.addEventListener("resize", fitViewport);
window.visualViewport?.addEventListener("scroll", fitViewport);
fitViewport();
renderKeys();
els.wrapToggle.addEventListener("click", () => {
  prefs.wrap = !prefs.wrap;
  savePrefs();
});

function notifyHint() {
  return pushSupported()
    ? "When an agent needs input or finishes, even with this page closed"
    : /iPhone|iPad/.test(navigator.userAgent)
      ? "On iPhone, add this page to the Home Screen and open it from there"
      : "This browser cannot show notifications for this page";
}

function renderSettings() {
  els.colorToggle.checked = prefs.color;
  els.notifyToggle.checked = prefs.notify;
  els.notifyToggle.disabled = !pushSupported();
  els.notifySub.textContent = notifyHint();
  renderNotifyButton();
}

// The header bell, beside Rest: one tap turns alerts on or off. A browser without push keeps a
// dim bell whose tap says why.
let notifyPending = false;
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
  const slot = button.querySelector(".icon");
  const want = on ? "bell" : "bellOff";
  if (slot.dataset.icon !== want) {
    slot.dataset.icon = want;
    slot.replaceChildren(icon(want));
  }
}

els.notifyButton.addEventListener("click", () => {
  if (notifyPending) return;
  if (!pushSupported()) {
    toast(notifyHint(), true);
    return;
  }
  notifyPending = true;
  renderNotifyButton();
  void setNotifications(!prefs.notify).finally(() => {
    notifyPending = false;
    renderNotifyButton();
  });
});

els.settingsOpen.addEventListener("click", () => {
  closeSwitcher();
  renderSettings();
  els.settings.hidden = false;
});
els.settingsClose.addEventListener("click", () => {
  els.settings.hidden = true;
});
els.settings.addEventListener("click", (event) => {
  if (event.target === els.settings) els.settings.hidden = true;
});
els.colorToggle.addEventListener("change", () => {
  prefs.color = els.colorToggle.checked;
  savePrefs();
  if (state.text) renderScreenText(state.text);
});
els.notifyToggle.addEventListener("change", () => void setNotifications(els.notifyToggle.checked));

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
  let subscription = await registration.pushManager.getSubscription();
  if (subscription && !sameBytes(subscription.options?.applicationServerKey, applicationServerKey)) {
    await subscription.unsubscribe();
    subscription = null;
  }
  subscription ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey });
  await api("push.subscribe", subscription.toJSON());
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
    toast(error.message || "Could not change notifications", true);
  }
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  renderSettings();
}

/** Renews the subscription on each load, so Terax has it again after it restarted. */
async function resumeNotifications() {
  if (!prefs.notify || !pushSupported()) return;
  if (Notification.permission !== "granted") {
    prefs.notify = false;
    storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
    return;
  }
  try {
    await subscribePush();
  } catch (error) {
    console.warn("[terax] could not renew notifications:", error);
  }
}

navigator.serviceWorker?.addEventListener("message", (event) => {
  if (event.data?.type === "open-leaf") openLeaf(event.data.leaf);
  if (event.data?.type === "open-view" && event.data.view === "mac") showView("mac");
});

els.wrap.addEventListener("scroll", () => {
  state.stickToBottom = nearBottom();
  els.toBottom.hidden = state.stickToBottom;
});
els.toBottom.addEventListener("click", () => {
  state.stickToBottom = true;
  els.wrap.scrollTop = els.wrap.scrollHeight;
});

window.addEventListener("resize", applyFont);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) {
    void refreshList();
    void refreshScreen();
    void refreshMac();
  }
});

function loop(fn, interval) {
  const tick = async () => {
    if (state.stopped) return;
    if (!document.hidden) await fn();
    setTimeout(tick, interval);
  };
  void tick();
}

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
  return n == null ? "—" : `${Math.round(n)}%`;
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
const AGENT_NAMES = { claude: "Claude", codex: "Codex", cursor: "Cursor", antigravity: "Antigravity" };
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

function sessionCard(session) {
  const status = sessionState(session);
  const card = el("li", `session ${status}`);
  const top = el("div", "s-top");
  top.append(el("span", "s-dot"));
  top.append(el("span", "s-name", session.name || session.project || AGENT_NAMES[session.agent] || "Session"));
  top.append(el("span", "s-state", STATE_NAMES[status]));
  card.append(top);
  const bottom = el("div", "s-bottom");
  if (session.project) {
    const chip = el("span", "chip");
    chip.append(el("span", "icon"), el("span", null, session.project));
    chip.firstChild.append(icon("folder"));
    bottom.append(chip);
  }
  if (session.badge != null) bottom.append(el("span", "s-badge", session.badge));
  const since = num(session.since);
  if (since != null) {
    const ago = span((Date.now() - since) / 1000);
    bottom.append(el("span", "s-time", status === "done" || status === "ended" ? `${ago} ago` : ago));
  }
  if (bottom.childNodes.length > 0) card.append(bottom);
  if (status === "input" && session.detail != null) card.append(el("div", "s-detail", session.detail));
  const leaf = num(session.leaf);
  if (status !== "ended") card.append(whereTag(session, leaf));
  if (leaf != null && status !== "ended") {
    card.classList.add("linked");
    card.setAttribute("role", "button");
    card.tabIndex = 0;
    card.setAttribute("aria-label", `Open the terminal of ${session.name || "this session"}`);
    card.addEventListener("click", () => openLeaf(leaf));
    card.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        openLeaf(leaf);
      }
    });
  }
  return card;
}

/**
 * Where a session runs: in one of Terax's terminals, which the phone can open and type into, or
 * in another app, which it can only watch.
 */
function whereTag(session, leaf) {
  if (leaf != null) {
    const tag = el("div", "s-where here");
    tag.append(icon("terminal"), el("span", null, "In Terax \u00b7 tap to control"), icon("chevron"));
    return tag;
  }
  const app = typeof session.app === "string" && session.app ? session.app : session.agent === "cursor" ? "Cursor" : null;
  return el("div", "s-where", `${app ? `In ${app}` : "Outside Terax"} \u00b7 view only`);
}

function sortedSessions() {
  const sessions = Array.isArray(state.mac?.sessions) ? state.mac.sessions : [];
  return sessions
    .map((session, index) => ({ session, index }))
    .sort((a, b) => STATE_ORDER[sessionState(a.session)] - STATE_ORDER[sessionState(b.session)] || a.index - b.index)
    .map((entry) => entry.session);
}

function countsNode(node, sessions) {
  const tally = { input: 0, running: 0, done: 0 };
  for (const session of sessions) {
    const status = sessionState(session);
    if (status === "input" || status === "running") tally[status] += 1;
    if (status === "done" || status === "ended") tally.done += 1;
  }
  node.replaceChildren(
    ...Object.entries(tally)
      .filter(([, count]) => count > 0)
      .map(([kind, count]) => el("span", kind, String(count))),
  );
}

function renderSessionsCount(sessions) {
  const input = sessions.filter((session) => sessionState(session) === "input").length;
  const live = sessions.filter((session) => sessionState(session) !== "ended").length;
  const shown = input || live;
  els.sessionsCount.hidden = shown === 0;
  els.sessionsCount.textContent = String(shown);
  els.sessionsCount.classList.toggle("alert", input > 0);
}

function renderSessionsView(sessions) {
  const present = AGENTS.filter((agent) => sessions.some((session) => session.agent === agent));
  if (state.sessionFilter !== "all" && !present.includes(state.sessionFilter)) state.sessionFilter = "all";
  els.sessionFilters.hidden = present.length < 2;
  els.sessionFilters.replaceChildren(
    ...["all", ...present].map((key) => {
      const button = el("button", null, key === "all" ? "All" : AGENT_NAMES[key]);
      button.type = "button";
      button.setAttribute("role", "tab");
      button.setAttribute("aria-selected", String(state.sessionFilter === key));
      button.addEventListener("click", () => {
        state.sessionFilter = key;
        renderMac();
      });
      return button;
    }),
  );
  const groups = (state.sessionFilter === "all" ? present : [state.sessionFilter]).map((agent) => {
    const own = sessions.filter((session) => session.agent === agent);
    const section = el("section", "card");
    const head = el("div", "group-head");
    const counts = el("span", "counts");
    countsNode(counts, own);
    head.append(mark(agent), el("span", null, AGENT_NAMES[agent]), counts);
    const list = el("ul", "session-list");
    list.append(...own.map((session) => sessionCard(session)));
    section.append(head, list);
    return section;
  });
  els.sessionGroups.replaceChildren(...groups);
  els.sessionsEmpty.hidden = groups.length > 0;
  els.sessionsEmpty.textContent = "No agents are running on the Mac.";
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
    cell("TEMP", temperature == null ? "\u2014" : `${Math.round(temperature)}\u00b0C`, { hot: temperature != null && temperature >= 85 }),
    cell("NET", `\u2193${compactSpeed(s.downKBps)}  \u2191${compactSpeed(s.upKBps)}`, { wide: true }),
  ];
  if (battery != null) cells.push(cell("BAT", `${num(battery.percent) ?? "\u2014"}%${battery.charging ? " +" : ""}`));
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
function syncRinger(afterDone) {
  if (afterDone?.alarm === true) startRinger();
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

async function refreshFromMac() {
  if (state.refreshing || state.stopped) return;
  state.refreshing = true;
  renderFresh();
  try {
    state.mac = await api("mac.status", { refresh: true });
    state.refreshedAt = Date.now();
    setLink(true);
    renderMac();
    setTimeout(renderFresh, 4100);
  } catch (error) {
    if (macRefused(error)) {
      toast("MenuTools sharing is off in Terax");
    } else if (error instanceof ApiError && error.status === 503) {
      setLink(true);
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
  const sessions = sortedSessions();
  renderSessionsCount(sessions);
  if (prefs.view === "sessions") renderSessionsView(sessions);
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
    if (button.dataset.view !== "terminals") button.hidden = !shared;
  }
  if (shared) return;
  state.mac = null;
  stopRinger();
  renderRest();
  els.sessionsCount.hidden = true;
  if (prefs.view !== "terminals") showView("terminals");
}

function macRefused(error) {
  if (!(error instanceof ApiError && error.status === 403)) return false;
  setLink(true);
  setMacShared(false);
  return true;
}

function showMacMissing(message) {
  state.mac = null;
  stopRinger();
  renderRest();
  renderFresh();
  els.sessionsCount.hidden = true;
  const text = `${message} Open MenuTools on the Mac to see agents, stats and power controls.`;
  els.macEmpty.textContent = text;
  els.macEmpty.hidden = false;
  els.macBody.hidden = true;
  els.sessionGroups.replaceChildren();
  els.sessionFilters.hidden = true;
  els.sessionsEmpty.textContent = text;
  els.sessionsEmpty.hidden = false;
}

async function refreshMac() {
  if (state.stopped || document.hidden) return;
  try {
    state.mac = await api("mac.status");
    setLink(true);
    setMacShared(true);
    renderMac();
  } catch (error) {
    if (macRefused(error)) return;
    if (error instanceof ApiError && error.status === 503) {
      setLink(true);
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
    try {
      state.mac = await api("mac.action", params);
    } catch (error) {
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
  prefs.view = VIEWS.includes(view) ? view : "terminals";
  storageSet(localStorage, PREFS_KEY, JSON.stringify(prefs));
  document.body.dataset.view = prefs.view;
  for (const button of els.views) button.setAttribute("aria-selected", String(button.dataset.view === prefs.view));
  renderTabs();
  if (prefs.view === "terminals") applyFont();
  else renderMac();
  if (!refresh) return;
  if (prefs.view === "terminals") {
    void refreshList();
    void refreshScreen();
  } else {
    void refreshMac();
  }
}

/** A question with one destructive answer; Cancel is the sheet's own button. */
function openConfirm(title, message, action, run) {
  els.sheetTitle.textContent = title;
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

async function pairWith(pairingKey) {
  try {
    const paired = await TeraxCrypto.pair(TeraxCrypto.unhex(pairingKey), (body) => post("/api/pair", {}, body));
    device = { id: paired.id, secret: TeraxCrypto.hex(paired.secret) };
    storageSet(localStorage, DEVICE_KEY, JSON.stringify(device));
    storageRemove(sessionStorage, PENDING_KEY);
    return null;
  } catch (error) {
    if (!(error instanceof ApiError)) return "Could not reach Terax. Check the connection and reload this page.";
    storageRemove(sessionStorage, PENDING_KEY);
    if (error.status === 409) return "Terax already has four phones paired. Remove one in Terax, then scan the code again.";
    device = loadDevice();
    return device ? null : "This code was already used or has expired. In Terax, show a new code and scan it.";
  }
}

function takeLeafFromAddress() {
  const match = /(?:^|[#&])leaf=(\d{1,9})(?:&|$)/.exec(location.hash);
  if (!match) return null;
  history.replaceState(null, "", location.pathname);
  return Number(match[1]);
}

// An alarm notification opens the Mac view, where the ringing tile stops it.
function takeViewFromAddress() {
  const match = /(?:^|[#&])view=(mac)(?:&|$)/.exec(location.hash);
  if (!match) return null;
  history.replaceState(null, "", location.pathname);
  return match[1];
}

async function start() {
  const leafFromAddress = takeLeafFromAddress();
  const viewFromAddress = takeViewFromAddress();
  if (!globalThis.crypto?.subtle || !globalThis.TeraxCrypto || !globalThis.TeraxScreen) {
    stop("This browser cannot open a secure connection. Open the link in an up-to-date browser.");
    return;
  }
  const pairingKey = takePairingKey();
  device = loadDevice();
  if (pairingKey) {
    const problem = await pairWith(pairingKey);
    if (problem) {
      stop(problem);
      return;
    }
  }
  if (!device) {
    stop("Open this page from the QR code shown in Terax.");
    return;
  }
  if (leafFromAddress != null) {
    prefs.view = "terminals";
    state.wantLeaf = leafFromAddress;
    state.wantUntil = Date.now() + 8000;
  }
  if (viewFromAddress) prefs.view = viewFromAddress;
  showView(prefs.view, false);
  renderNotifyButton();
  await refreshMac();
  if (prefs.view === "terminals") await refreshList();
  void resumeNotifications();
  loop(refreshScreen, SCREEN_INTERVAL_MS);
  setTimeout(() => loop(refreshList, LIST_INTERVAL_MS), LIST_INTERVAL_MS);
  setTimeout(macLoop, prefs.view === "terminals" ? 1500 : MAC_INTERVAL_MS);
}

void start();
