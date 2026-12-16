/**
 * Physical key codes matching Ghostty's internal Key enum.
 * These values are used by Ghostty's key encoder to produce correct escape sequences.
 * Reference: ghostty/src/input/key.zig
 */
export const UNIDENTIFIED = 0;

// Writing System Keys
export const GRAVE = 1; // ` and ~
export const BACKSLASH = 2; // \ and |
export const BRACKET_LEFT = 3; // [ and {
export const BRACKET_RIGHT = 4; // ] and }
export const COMMA = 5; // , and <
export const ZERO = 6;
export const ONE = 7;
export const TWO = 8;
export const THREE = 9;
export const FOUR = 10;
export const FIVE = 11;
export const SIX = 12;
export const SEVEN = 13;
export const EIGHT = 14;
export const NINE = 15;
export const EQUAL = 16; // = and +
export const INTL_BACKSLASH = 17;
export const INTL_RO = 18;
export const INTL_YEN = 19;
export const A = 20;
export const B = 21;
export const C = 22;
export const D = 23;
export const E = 24;
export const F = 25;
export const G = 26;
export const H = 27;
export const I = 28;
export const J = 29;
export const K = 30;
export const L = 31;
export const M = 32;
export const N = 33;
export const O = 34;
export const P = 35;
export const Q = 36;
export const R = 37;
export const S = 38;
export const T = 39;
export const U = 40;
export const V = 41;
export const W = 42;
export const X = 43;
export const Y = 44;
export const Z = 45;
export const MINUS = 46; // - and _
export const PERIOD = 47; // . and >
export const QUOTE = 48; // ' and "
export const SEMICOLON = 49; // ; and :
export const SLASH = 50; // / and ?

// Functional Keys
export const ALT_LEFT = 51;
export const ALT_RIGHT = 52;
export const BACKSPACE = 53;
export const CAPS_LOCK = 54;
export const CONTEXT_MENU = 55;
export const CONTROL_LEFT = 56;
export const CONTROL_RIGHT = 57;
export const ENTER = 58;
export const META_LEFT = 59;
export const META_RIGHT = 60;
export const SHIFT_LEFT = 61;
export const SHIFT_RIGHT = 62;
export const SPACE = 63;
export const TAB = 64;
export const CONVERT = 65;
export const KANA_MODE = 66;
export const NON_CONVERT = 67;

// Control Pad Section
export const DELETE = 68;
export const END = 69;
export const HELP = 70;
export const HOME = 71;
export const INSERT = 72;
export const PAGE_DOWN = 73;
export const PAGE_UP = 74;

// Arrow Pad Section
export const DOWN = 75;
export const LEFT = 76;
export const RIGHT = 77;
export const UP = 78;

// Numpad Section
export const NUM_LOCK = 79;
export const KP_0 = 80;
export const KP_1 = 81;
export const KP_2 = 82;
export const KP_3 = 83;
export const KP_4 = 84;
export const KP_5 = 85;
export const KP_6 = 86;
export const KP_7 = 87;
export const KP_8 = 88;
export const KP_9 = 89;
export const KP_PLUS = 90; // Keypad +
export const KP_BACKSPACE = 91;
export const KP_CLEAR = 92;
export const KP_CLEAR_ENTRY = 93;
export const KP_COMMA = 94;
export const KP_PERIOD = 95; // Keypad .
export const KP_DIVIDE = 96; // Keypad /
export const KP_ENTER = 97; // Keypad Enter
export const KP_EQUAL = 98;
export const KP_MEMORY_ADD = 99;
export const KP_MEMORY_CLEAR = 100;
export const KP_MEMORY_RECALL = 101;
export const KP_MEMORY_STORE = 102;
export const KP_MEMORY_SUBTRACT = 103;
export const KP_MULTIPLY = 104; // Keypad *
export const KP_PAREN_LEFT = 105;
export const KP_PAREN_RIGHT = 106;
export const KP_MINUS = 107; // Keypad -
export const KP_SEPARATOR = 108;
export const NUMPAD_UP = 109;
export const NUMPAD_DOWN = 110;
export const NUMPAD_RIGHT = 111;
export const NUMPAD_LEFT = 112;
export const NUMPAD_BEGIN = 113;
export const NUMPAD_HOME = 114;
export const NUMPAD_END = 115;
export const NUMPAD_INSERT = 116;
export const NUMPAD_DELETE = 117;
export const NUMPAD_PAGE_UP = 118;
export const NUMPAD_PAGE_DOWN = 119;

// Function Keys
export const ESCAPE = 120;
export const F1 = 121;
export const F2 = 122;
export const F3 = 123;
export const F4 = 124;
export const F5 = 125;
export const F6 = 126;
export const F7 = 127;
export const F8 = 128;
export const F9 = 129;
export const F10 = 130;
export const F11 = 131;
export const F12 = 132;
export const F13 = 133;
export const F14 = 134;
export const F15 = 135;
export const F16 = 136;
export const F17 = 137;
export const F18 = 138;
export const F19 = 139;
export const F20 = 140;
export const F21 = 141;
export const F22 = 142;
export const F23 = 143;
export const F24 = 144;
export const F25 = 145;
export const FN_LOCK = 146;
export const PRINT_SCREEN = 147;
export const SCROLL_LOCK = 148;
export const PAUSE = 149;

// Media Keys
export const BROWSER_BACK = 150;
export const BROWSER_FAVORITES = 151;
export const BROWSER_FORWARD = 152;
export const BROWSER_HOME = 153;
export const BROWSER_REFRESH = 154;
export const BROWSER_SEARCH = 155;
export const BROWSER_STOP = 156;
export const EJECT = 157;
export const LAUNCH_APP_1 = 158;
export const LAUNCH_APP_2 = 159;
export const LAUNCH_MAIL = 160;
export const MEDIA_PLAY_PAUSE = 161;
export const MEDIA_SELECT = 162;
export const MEDIA_STOP = 163;
export const MEDIA_TRACK_NEXT = 164;
export const MEDIA_TRACK_PREVIOUS = 165;
export const POWER = 166;
export const SLEEP = 167;
export const AUDIO_VOLUME_DOWN = 168;
export const AUDIO_VOLUME_MUTE = 169;
export const AUDIO_VOLUME_UP = 170;
export const WAKE_UP = 171;

// Clipboard Keys
export const COPY = 172;
export const CUT = 173;
export const PASTE = 174;
