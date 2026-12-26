import * as keyCodes from "./keys";

// ============================================================================
// Key Encoder Types
// ============================================================================

/**
 * Kitty keyboard protocol flags
 * From include/ghostty/vt/key/encoder.h
 */
export enum KittyKeyFlags {
  DISABLED = 0,
  DISAMBIGUATE = 1 << 0, // Disambiguate escape codes
  REPORT_EVENTS = 1 << 1, // Report press and release
  REPORT_ALTERNATES = 1 << 2, // Report alternate key codes
  REPORT_ALL = 1 << 3, // Report all events
  REPORT_ASSOCIATED = 1 << 4, // Report associated text
  ALL = 0x1f, // All flags enabled
}

/**
 * Key encoder options
 */
export enum KeyEncoderOption {
  CURSOR_KEY_APPLICATION = 0, // DEC mode 1
  KEYPAD_KEY_APPLICATION = 1, // DEC mode 66
  IGNORE_KEYPAD_WITH_NUMLOCK = 2, // DEC mode 1035
  ALT_ESC_PREFIX = 3, // DEC mode 1036
  MODIFY_OTHER_KEYS_STATE_2 = 4, // xterm modifyOtherKeys
  KITTY_KEYBOARD_FLAGS = 5, // Kitty protocol flags
}

/**
 * Key action
 */
export enum KeyAction {
  RELEASE = 0,
  PRESS = 1,
  REPEAT = 2,
}

// Re-export the namespace so unused key codes can be tree-shaken.
export { keyCodes as Key };
export type Key = (typeof keyCodes)[keyof typeof keyCodes];

/**
 * Modifier keys
 */
export enum Mods {
  NONE = 0,
  SHIFT = 1 << 0,
  CTRL = 1 << 1,
  ALT = 1 << 2,
  SUPER = 1 << 3, // Windows/Command key
  CAPSLOCK = 1 << 4,
  NUMLOCK = 1 << 5,
}

/**
 * Key event structure
 */
export interface KeyEvent {
  action: KeyAction;
  key: Key;
  mods: Mods;
  consumedMods?: Mods;
  composing?: boolean;
  utf8?: string;
  unshiftedCodepoint?: number;
}

// ============================================================================
// WASM Exports Interface
// ============================================================================

/**
 * Interface for libghostty-vt WASM exports
 */
export interface GhosttyWasmExports extends WebAssembly.Exports {
  memory: WebAssembly.Memory;

  // Memory helpers
  ghostty_wasm_alloc_opaque(): number;
  ghostty_wasm_free_opaque(ptr: number): void;
  ghostty_wasm_alloc_u8_array(len: number): number;
  ghostty_wasm_free_u8_array(ptr: number, len: number): void;
  ghostty_wasm_alloc_u16_array(len: number): number;
  ghostty_wasm_free_u16_array(ptr: number, len: number): void;
  ghostty_wasm_alloc_u8(): number;
  ghostty_wasm_free_u8(ptr: number): void;
  ghostty_wasm_alloc_usize(): number;
  ghostty_wasm_free_usize(ptr: number): void;

  // SGR parser
  ghostty_sgr_new(allocator: number, parserPtrPtr: number): number;
  ghostty_sgr_free(parser: number): void;
  ghostty_sgr_reset(parser: number): void;
  ghostty_sgr_set_params(
    parser: number,
    paramsPtr: number,
    subsPtr: number,
    paramsLen: number
  ): number;
  ghostty_sgr_next(parser: number, attrPtr: number): boolean;
  ghostty_sgr_attribute_tag(attrPtr: number): number;
  ghostty_sgr_attribute_value(attrPtr: number, tagPtr: number): number;
  ghostty_wasm_alloc_sgr_attribute(): number;
  ghostty_wasm_free_sgr_attribute(ptr: number): void;

  // Key encoder
  ghostty_key_encoder_new(allocator: number, encoderPtrPtr: number): number;
  ghostty_key_encoder_free(encoder: number): void;
  ghostty_key_encoder_setopt(encoder: number, option: number, valuePtr: number): number;
  ghostty_key_encoder_encode(
    encoder: number,
    eventPtr: number,
    bufPtr: number,
    bufLen: number,
    writtenPtr: number
  ): number;

  // Key event
  ghostty_key_event_new(allocator: number, eventPtrPtr: number): number;
  ghostty_key_event_free(event: number): void;
  ghostty_key_event_set_action(event: number, action: number): void;
  ghostty_key_event_set_key(event: number, key: number): void;
  ghostty_key_event_set_mods(event: number, mods: number): void;
  ghostty_key_event_set_utf8(event: number, ptr: number, len: number): void;

  // Terminal lifecycle
  ghostty_terminal_new(cols: number, rows: number): TerminalHandle;
  ghostty_terminal_new_with_config(cols: number, rows: number, configPtr: number): TerminalHandle;
  ghostty_terminal_free(terminal: TerminalHandle): void;
  ghostty_terminal_resize(terminal: TerminalHandle, cols: number, rows: number): void;
  ghostty_terminal_write(terminal: TerminalHandle, dataPtr: number, dataLen: number): void;

  // RenderState API - high-performance rendering (ONE call gets ALL data)
  ghostty_render_state_update(terminal: TerminalHandle): number; // 0=none, 1=partial, 2=full
  ghostty_render_state_get_cols(terminal: TerminalHandle): number;
  ghostty_render_state_get_rows(terminal: TerminalHandle): number;
  ghostty_render_state_get_cursor_x(terminal: TerminalHandle): number;
  ghostty_render_state_get_cursor_y(terminal: TerminalHandle): number;
  ghostty_render_state_get_cursor_visible(terminal: TerminalHandle): boolean;
  ghostty_render_state_get_cursor_blinking(terminal: TerminalHandle): boolean;
  ghostty_render_state_get_cursor_style(terminal: TerminalHandle): number;
  ghostty_render_state_get_bg_color(terminal: TerminalHandle): number; // 0xRRGGBB
  ghostty_render_state_get_fg_color(terminal: TerminalHandle): number; // 0xRRGGBB
  ghostty_render_state_is_row_dirty(terminal: TerminalHandle, row: number): boolean;
  ghostty_render_state_mark_clean(terminal: TerminalHandle): void;
  ghostty_render_state_get_viewport(
    terminal: TerminalHandle,
    bufPtr: number,
    bufLen: number
  ): number; // Returns total cells written or -1 on error
  ghostty_render_state_get_grapheme(
    terminal: TerminalHandle,
    row: number,
    col: number,
    bufPtr: number,
    bufLen: number
  ): number; // Returns count of codepoints or -1 on error

  // Terminal modes
  ghostty_terminal_is_alternate_screen(terminal: TerminalHandle): boolean;
  ghostty_terminal_has_mouse_tracking(terminal: TerminalHandle): number;
  ghostty_terminal_get_mode(terminal: TerminalHandle, mode: number, isAnsi: boolean): number;
  ghostty_terminal_set_cursor_style(terminal: TerminalHandle, style: number): void;
  ghostty_terminal_set_cursor_blinking(
    terminal: TerminalHandle,
    blinking: boolean
  ): void;

  // Scrollback API
  ghostty_terminal_get_scrollback_length(terminal: TerminalHandle): number;
  ghostty_terminal_get_scrollback_line(
    terminal: TerminalHandle,
    offset: number,
    bufPtr: number,
    bufLen: number
  ): number; // Returns cells written or -1 on error
  ghostty_terminal_get_scrollback_grapheme(
    terminal: TerminalHandle,
    offset: number,
    col: number,
    bufPtr: number,
    bufLen: number
  ): number; // Returns codepoint count or -1 on error
  ghostty_terminal_is_row_wrapped(terminal: TerminalHandle, row: number): number;
  ghostty_terminal_is_scrollback_row_wrapped(
    terminal: TerminalHandle,
    offset: number
  ): number;

  // Hyperlink API
  ghostty_terminal_get_hyperlink_uri(
    terminal: TerminalHandle,
    row: number,
    col: number,
    bufPtr: number,
    bufLen: number
  ): number; // Returns bytes written, 0 if no hyperlink, -1 on error
  ghostty_terminal_get_scrollback_hyperlink_uri(
    terminal: TerminalHandle,
    offset: number,
    col: number,
    bufPtr: number,
    bufLen: number
  ): number; // Returns bytes written, 0 if no hyperlink, -1 on error

  // Response API (for DSR and other terminal queries)
  ghostty_terminal_has_response(terminal: TerminalHandle): boolean;
  ghostty_terminal_read_response(terminal: TerminalHandle, bufPtr: number, bufLen: number): number; // Returns bytes written, 0 if no response, -1 on error

  // Length-prefixed semantic event API
  ghostty_terminal_has_events(terminal: TerminalHandle): boolean;
  ghostty_terminal_read_events(
    terminal: TerminalHandle,
    bufPtr: number,
    bufLen: number
  ): number;
  ghostty_terminal_take_dropped_events(terminal: TerminalHandle): number;
}

// ============================================================================
// Terminal Types
// ============================================================================

/**
 * Dirty state from RenderState
 */
export enum DirtyState {
  NONE = 0,
  PARTIAL = 1,
  FULL = 2,
}

/**
 * Cursor state from RenderState (8 bytes packed)
 * Layout: x(u16) + y(u16) + viewport_x(i16) + viewport_y(i16) + visible(bool) + blinking(bool) + style(u8) + _pad(u8)
 */
export interface RenderStateCursor {
  x: number;
  y: number;
  viewportX: number; // -1 if not in viewport
  viewportY: number;
  visible: boolean;
  blinking: boolean;
  style: 'block' | 'underline' | 'bar';
}

/**
 * Colors from RenderState (12 bytes packed)
 */
export interface RenderStateColors {
  background: RGB;
  foreground: RGB;
  cursor: RGB | null;
}

/**
 * Terminal configuration (passed to ghostty_terminal_new_with_config)
 * All color values use 0xRRGGBB format. A value of 0 means "use default".
 */
export interface GhosttyTerminalConfig {
  scrollbackLimit?: number;
  fgColor?: number;
  bgColor?: number;
  cursorColor?: number;
  palette?: number[];
  cursorStyle?: 'block' | 'underline' | 'bar';
  cursorBlink?: boolean;
}

/**
 * Size of GhosttyTerminalConfig struct in WASM memory (bytes).
 * Layout: four u32 values + palette[16] + cursor style/blink + 2 bytes padding.
 */
export const GHOSTTY_CONFIG_SIZE = 84;

/**
 * Opaque terminal pointer (WASM memory address)
 */
export type TerminalHandle = number;

export type GhosttyTerminalEvent =
  | { readonly type: "bell" }
  | { readonly type: "title"; readonly title: string }
  | { readonly type: "pwd"; readonly uri: string }
  | {
      readonly type: "clipboard";
      readonly selection: string;
      readonly data: string;
    }
  | {
      readonly type: "notification";
      readonly title: string;
      readonly body: string;
    }
  | { readonly type: "prompt-start"; readonly marker?: number }
  | { readonly type: "prompt-continuation" }
  | { readonly type: "prompt-end"; readonly blockInput?: boolean }
  | { readonly type: "end-of-input"; readonly marker?: number; readonly command?: string }
  | {
      readonly type: "end-of-command";
      readonly exitCode: number | null;
      readonly marker?: number;
    }
  | { readonly type: "screen-cleared" }
  | { readonly type: "synchronized-output-reset" }
  | { readonly type: "overflow"; readonly dropped: number };

/**
 * Cell structure matching ghostty_cell_t in C (16 bytes)
 */
export interface GhosttyCell {
  codepoint: number; // u32 (Unicode codepoint - first codepoint of grapheme)
  fg_r: number; // u8 (foreground red)
  fg_g: number; // u8 (foreground green)
  fg_b: number; // u8 (foreground blue)
  bg_r: number; // u8 (background red)
  bg_g: number; // u8 (background green)
  bg_b: number; // u8 (background blue)
  flags: number; // u8 (style flags bitfield)
  width: number; // u8 (character width: 1=normal, 2=wide, etc.)
  hyperlink_id: number; // u16 (0 = no link, >0 = hyperlink ID in set)
  grapheme_len: number; // u8 (number of extra codepoints beyond first)
}

export interface PackedViewport {
  readonly bytes: Uint8Array;
  readonly cellCount: number;
  readonly cellStride: 16;
  readonly cols: number;
  readonly rows: number;
}

/**
 * RGB color
 */
interface RGB {
  r: number;
  g: number;
  b: number;
}

/**
 * Cell style flags (bitfield)
 */
export enum CellFlags {
  BOLD = 1 << 0,
  ITALIC = 1 << 1,
  UNDERLINE = 1 << 2,
  STRIKETHROUGH = 1 << 3,
  INVERSE = 1 << 4,
  INVISIBLE = 1 << 5,
  BLINK = 1 << 6,
  FAINT = 1 << 7,
}
