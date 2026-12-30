import { pendingNativeWrite } from "@/core/textClipboard";
import type { ImeAnchor } from "@/features/terminal/ghostty/input/ImeAnchor";
import type { TerminalMouse } from "@/features/terminal/ghostty/input/TerminalMouse";
import { TerminalInputProxy } from "@/features/terminal/ghostty/input/TerminalInputProxy";
import { TerminalNativeSelection } from "@/features/terminal/ghostty/input/TerminalNativeSelection";
import {
  type PasteSnapshot,
  readTerminalClipboard,
  terminalPasteSnapshot,
} from "@/features/terminal/lib/terminalClipboard";
import { Key, KeyAction, type KeyEvent } from "@terax/ghostty-core/protocol";
import type { GhosttyTerminalModelApi } from "../GhosttyTerminalModel";
import {
  buildKeyEvent,
  canonicalKittyPress,
  ignoredForIme,
  isLayoutKey,
  KITTY_REPORT_EVENT_TYPES,
  type KeyContext,
  type KeyRoute,
  keyModifiers,
  routeKeyDown,
} from "./keyRouting";
import { type MacOptionAsAlt, optionActsAsMeta } from "./macOptionAsAlt";
import { encodeTerminalPaste } from "./terminalInputEncoding";
import {
  cursorKeySequence,
  DEFAULT_SCROLL_SPEED,
  MAX_WHEEL_REPORTS_PER_EVENT,
  WheelAccumulator,
  wheelLines,
  wheelRoute,
  wheelUnits,
} from "./terminalWheel";

const DUPLICATE_INPUT_WINDOW_MS = 75;
const PASTE_READ_TIMEOUT_MS = 3000;
const MAX_QUEUED_PASTES = 32;
const MODE_CURSOR_KEYS = 1;
const MODE_ALTERNATE_SCROLL = 1007;

type InputSource =
  | "keydown"
  | "beforeinput"
  | "input"
  | "composition"
  | "paste";

type QueuedPaste = {
  readonly cancel: () => void;
  deliver?: () => void;
};

export type GhosttyInputControllerOptions = {
  readonly model: GhosttyTerminalModelApi;
  readonly input: HTMLTextAreaElement;
  readonly pointerTarget: HTMLElement;
  readonly imeFont?: () => string;
  readonly cellSize: () => { width: number; height: number };
  /** CSS pixels the drawn grid is moved up inside the pointer target; zero when absent. */
  readonly gridShiftY?: () => number;
  readonly onData: (bytes: Uint8Array, paste?: boolean) => void;
  readonly onCopy: () => boolean;
  readonly getSelection?: () => string | null;
  /** Let the prompt capture its target before an asynchronous clipboard read. */
  readonly onPaste?: (text: PasteSnapshot) => boolean;
  readonly onText?: (text: string) => boolean;
  readonly onKeyDown?: (event: KeyboardEvent) => boolean;
  /** Which Option key acts as Alt (Meta); read per key so a preference change applies at once. */
  readonly macOptionAsAlt?: () => MacOptionAsAlt;
  readonly isMac?: boolean;
  readonly isWindows?: boolean;
  /** Selected-placeholder input proxy (a macOS WebKit fix); defaults to `isMac`. */
  readonly inputPlaceholder?: boolean;
  /** Wheel distance multiplier; read per event so a preference change applies at once. */
  readonly scrollSpeed?: () => number;
};

export class GhosttyInputController {
  private readonly encoder = new TextEncoder();
  private readonly isMac: boolean;
  private readonly proxy: TerminalInputProxy;
  private imeAnchor: ImeAnchor | null = null;
  private mouse: TerminalMouse | null = null;
  private readonly nativeSelection: TerminalNativeSelection | null;
  readonly copyNativeSelection?: () => boolean;
  private readonly keyContext: KeyContext;
  private readonly pressedKeys = new Map<string, KeyEvent>();
  /** Ctrl+V presses waiting on the clipboard: the key may be released before the read ends. */
  private readonly pasteKeys = new Map<
    string,
    { released: boolean; mods?: KeyEvent["mods"] }
  >();
  private readonly wheel = new WheelAccumulator();
  private readonly pasteQueue = new Set<QueuedPaste>();
  private dropTarget?: (insert: () => void) => void | Promise<void>;
  private insertingDrop = false;
  private composing = false;
  /** Kept for an anchor that loads after the first keys. */
  private composition = "";
  private optionKeys = 0;
  private lastData = "";
  private lastSource: InputSource | null = null;
  private lastDataAt = 0;
  private disposed = false;

  constructor(private readonly options: GhosttyInputControllerOptions) {
    const userAgent =
      typeof navigator === "undefined" ? "" : navigator.userAgent;
    this.isMac = options.isMac ?? /Mac|iPhone|iPad/.test(userAgent);
    const isWindows =
      options.isWindows ?? (!this.isMac && /Windows/.test(userAgent));
    this.keyContext = {
      isMac: this.isMac,
      isWindows,
      optionIsMeta: () =>
        optionActsAsMeta(options.macOptionAsAlt?.() ?? "off", this.optionKeys),
      composing: () => this.composing,
      alternateScreen: () => options.model.modes().alternateScreen,
      kittyFlags: () => this.kittyFlags(),
    };
    this.proxy = new TerminalInputProxy(options.input, {
      placeholder: options.inputPlaceholder ?? this.isMac,
    });
    // Only the native model needs an asynchronous read beyond the viewport.
    this.copyNativeSelection =
      options.model.selectionTextAsync && options.onCopy;
    this.nativeSelection = options.getSelection
      ? new TerminalNativeSelection({
          proxy: this.proxy,
          input: options.input,
          target: options.pointerTarget,
          getSelection: options.getSelection,
          hasNativeSelection:
            this.copyNativeSelection &&
            (() => !!options.model.trackedSelection?.()),
          copySelection: options.onCopy,
          mouseTracking: () => options.model.modes().mouseTracking,
          isMac: this.isMac,
        })
      : null;
    for (const [target, type, listener, listenerOptions] of this.listeners())
      target.addEventListener(type, listener, listenerOptions);
    this.loadCold(
      "IME anchor",
      () => import("./ImeAnchor"),
      ({ ImeAnchor }) => {
        this.imeAnchor = new ImeAnchor(
          options.input,
          () => this.cursorCell(),
          options.imeFont,
        );
        if (!this.composing) return;
        this.imeAnchor.begin();
        this.imeAnchor.update(this.composition);
      },
    );
    this.loadCold(
      "mouse reporting",
      () => import("./TerminalMouse"),
      ({ TerminalMouse }) => {
        this.mouse = new TerminalMouse({
          model: options.model,
          pointerTarget: options.pointerTarget,
          cellSize: options.cellSize,
          gridShiftY: options.gridShiftY,
          send: (report) => {
            if (!this.disposed) options.onData(report);
          },
        });
      },
    );
  }

  /**
   * Cold paths load apart from the keyboard: only composing users need the
   * anchor and only programs that track the mouse need the reports. Each loads
   * on its own, is retried once and reported once if it still fails; the
   * keyboard works without them.
   */
  private loadCold<T>(
    name: string,
    load: () => Promise<T>,
    use: (module: T) => void,
    retry = true,
  ): void {
    void load().then(
      (module) => {
        if (!this.disposed) use(module);
      },
      (error: unknown) => {
        if (this.disposed) return;
        if (retry) this.loadCold(name, load, use, false);
        else console.warn(`Terax: ${name} failed to load`, error);
      },
    );
  }

  paste(text: PasteSnapshot): void {
    if (this.disposed || !text) return;
    this.lastData = "";
    this.nativeSelection?.reset();
    if (this.options.onPaste?.(text)) return;
    if (!this.deferPaste(text, this.deliverPaste) && typeof text === "string")
      this.deliverPaste(text);
  }

  // A file drop can still be resolving paths when Ctrl+C clears this queue.
  // Keep the same target until then, even if the clipboard is idle.
  fileDropTarget() {
    this.dropTarget ??= (insert) => {
      if (!this.pasteQueue.size) return insert();
      return new Promise<void>((resolve, reject) => {
        this.enqueuePaste({
          cancel: resolve,
          deliver: () => {
            this.insertingDrop = true;
            try {
              insert();
              resolve();
            } catch (error) {
              reject(error);
            } finally {
              this.insertingDrop = false;
            }
          },
        });
        this.drainPastes();
      });
    };
    return this.dropTarget;
  }

  // Leave synchronous pastes to the caller, including CodeMirror in block mode.
  deferPaste(text: PasteSnapshot, insert: (value: string) => void): boolean {
    if (typeof text !== "string") {
      this.readPaste((fresh) => {
        if (fresh) insert(fresh);
      }, text);
      return true;
    }
    // A drop at the head of the queue must stay ahead of later pastes.
    if (this.pasteQueue.size === 0 || this.insertingDrop) return false;
    this.enqueuePaste({ deliver: () => insert(text), cancel: () => {} });
    this.drainPastes();
    return true;
  }

  private readonly deliverPaste = (text: string): void => {
    if (this.options.model.nativeInput) {
      this.options.model.scrollToBottom();
      this.options.model.nativeInput({ kind: "paste", text });
      return;
    }
    this.emitText(
      encodeTerminalPaste(text, this.options.model.modes().bracketedPaste),
      "paste",
      false,
    );
  };

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.cancelPendingPastes();
    this.pasteKeys.clear();
    this.imeAnchor?.end();
    this.mouse?.dispose();
    this.nativeSelection?.dispose();
    this.proxy.dispose();
    this.pressedKeys.clear();
    for (const [target, type, listener] of this.listeners())
      target.removeEventListener(type, listener);
  }

  private listeners(): [
    EventTarget,
    string,
    EventListener,
    AddEventListenerOptions?,
  ][] {
    const { input, pointerTarget } = this.options;
    return [
      [input, "keydown", this.handleKeyDown as EventListener],
      [input, "keyup", this.handleKeyUp as EventListener],
      [input, "beforeinput", this.handleTextInput as EventListener],
      [input, "input", this.handleTextInput as EventListener],
      [input, "compositionstart", this.handleCompositionStart],
      [
        input,
        "compositionupdate",
        this.handleCompositionUpdate as EventListener,
      ],
      [input, "compositionend", this.handleCompositionEnd as EventListener],
      [input, "paste", this.handlePaste as EventListener],
      [input, "focus", this.handleFocus],
      [input, "blur", this.handleBlur],
      [
        pointerTarget,
        "wheel",
        this.handleWheel as EventListener,
        { passive: false },
      ],
    ];
  }

  private kittyFlags(): number {
    return this.options.model.kittyKeyboardFlags?.() ?? 0;
  }

  /** Which Option keys are held (1 left, 2 right): a key event does not say. */
  private trackOptionKeys(event: KeyboardEvent, down: boolean): void {
    const bit =
      event.code === "AltLeft" ? 1 : event.code === "AltRight" ? 2 : 0;
    if (bit)
      this.optionKeys = down ? this.optionKeys | bit : this.optionKeys & ~bit;
    if (!event.altKey) this.optionKeys = 0;
  }

  private readonly handleKeyDown = (event: KeyboardEvent): void => {
    this.nativeSelection?.reset();
    this.trackOptionKeys(event, true);
    if (ignoredForIme(event, this.keyContext)) return;

    let route = routeKeyDown(event, this.keyContext);
    if (route.kind === "paste") {
      this.lastData = "";
      consume(event);
      this.pasteFromClipboard(event, route);
      return;
    }
    if (route.kind === "copy") {
      if (this.options.onCopy()) {
        consume(event);
        return;
      }
      route = routeKeyDown(event, this.keyContext, true);
    }

    if (this.options.onKeyDown?.(event)) {
      consume(event);
      return;
    }

    switch (route.kind) {
      case "bytes":
        consume(event);
        if (route.text === "\x03") this.cancelPendingPastes();
        this.emitText(route.text, "keydown");
        return;
      case "text":
        consume(event);
        this.emitText(
          route.text,
          "keydown",
          true,
          true,
          true,
          route.key === null ? undefined : { event, key: route.key },
        );
        return;
      case "key": {
        if (this.sendNativeKeyDown(event, route.key, route.utf8)) {
          consume(event);
          return;
        }
        const encoded = this.encodeKeyDown(event, route.key, route.utf8);
        if (encoded.byteLength > 0) {
          consume(event);
          this.cancelOnInterrupt(event, encoded);
          this.options.model.scrollToBottom();
          this.options.onData(encoded);
        }
        return;
      }
      default:
        return;
    }
  };

  private enqueuePaste(entry: QueuedPaste): void {
    if (this.pasteQueue.size === MAX_QUEUED_PASTES) {
      const oldest = this.pasteQueue.values().next().value;
      if (oldest) {
        this.pasteQueue.delete(oldest);
        oldest.cancel();
      }
    }
    this.pasteQueue.add(entry);
  }

  private pasteFromClipboard(
    event: KeyboardEvent,
    route: Extract<KeyRoute, { kind: "paste" }>,
  ): void {
    // Ctrl+V is also a key: an application that reads the clipboard itself (an
    // image paste) gets it when there is no text to paste.
    const { code } = event;
    // A repeat must not replace the pending press that the next keyup releases.
    if (event.repeat && this.pasteKeys.has(code)) return;
    const read = readTerminalClipboard();
    if (this.options.onPaste?.(read)) return;
    const flags = this.kittyFlags();
    const data = route.forwardKeyWhenEmpty
      ? buildKeyEvent(event, Key.V, KeyAction.PRESS, flags)
      : null;
    const encoded =
      data && !this.options.model.nativeInput
        ? this.options.model.encodeKey(data)
        : null;
    const waiting: { released: boolean; mods?: KeyEvent["mods"] } = {
      released: false,
    };
    if (data) this.pasteKeys.set(code, waiting);
    this.readPaste((text) => {
      if (this.pasteKeys.get(code) === waiting) this.pasteKeys.delete(code);
      if (this.disposed || text === null) return;
      if (text) {
        this.deliverPaste(text);
        return;
      }
      if (data && this.options.model.nativeInput) {
        const accepted = this.options.model.nativeInput({
          kind: "key",
          ...data,
        });
        // The native encoder sees the mode at delivery, after the clipboard
        // read. It suppresses releases for presses it encoded as plain text.
        if (!accepted) return;
        if (waiting.released)
          this.options.model.nativeInput({
            kind: "key",
            ...data,
            action: KeyAction.RELEASE,
            mods: waiting.mods ?? data.mods,
          });
        else this.pressedKeys.set(code, data);
        return;
      }
      if (!data || !encoded || encoded.byteLength === 0) return;
      this.options.onData(
        (flags & KITTY_REPORT_EVENT_TYPES) !== 0
          ? canonicalKittyPress(encoded)
          : encoded,
      );
      // A press that went out as plain text has no release to report.
      if (this.disposed || encoded[0] !== 0x1b) return;
      if (!waiting.released) {
        this.pressedKeys.set(code, data);
        return;
      }
      const release = this.options.model.encodeKey({
        ...data,
        action: KeyAction.RELEASE,
        mods: waiting.mods ?? data.mods,
      });
      if (release.byteLength > 0) this.options.onData(release);
    }, read);
  }

  private readPaste(
    deliver: (text: string | null) => void,
    read: Promise<string | null>,
  ): void {
    let expire = () => {};
    const deadline = new Promise<null>((resolve) => {
      expire = () => resolve(null);
    });
    // A native copy may spend its first deadline reading the selection.
    // Allow a separate bounded interval for the clipboard write to finish.
    const timer = setTimeout(
      expire,
      pendingNativeWrite ? 2 * PASTE_READ_TIMEOUT_MS : PASTE_READ_TIMEOUT_MS,
    );
    const entry: QueuedPaste = {
      cancel: () => {
        clearTimeout(timer);
        expire();
        deliver(null);
      },
    };
    this.enqueuePaste(entry);
    const finish = (text: string | null) => {
      clearTimeout(timer);
      if (this.pasteQueue.has(entry)) entry.deliver = () => deliver(text);
      this.drainPastes();
    };
    void Promise.race([read, deadline])
      .catch(() => "")
      .then(finish);
  }

  private cancelOnInterrupt(event: KeyboardEvent, encoded?: Uint8Array): void {
    if (!this.dropTarget && this.pasteQueue.size === 0) return;
    if (encoded?.byteLength === 1) {
      if (encoded[0] === 3) this.cancelPendingPastes();
      return;
    }
    // Native input is encoded in the PTY. Legacy Ctrl falls back to the
    // physical key on non-Latin layouts, while Kitty reports the character.
    if (
      event.ctrlKey &&
      !event.shiftKey &&
      !event.altKey &&
      !event.metaKey &&
      (this.kittyFlags() === 0
        ? isLayoutKey(event, "c")
        : event.key.toLowerCase() === "c")
    )
      this.cancelPendingPastes();
  }

  invalidateDropTarget(): void {
    this.dropTarget = undefined;
  }

  cancelPendingPastes(): void {
    this.invalidateDropTarget();
    for (const entry of this.pasteQueue) entry.cancel();
    this.pasteQueue.clear();
  }

  private drainPastes(): void {
    for (const entry of this.pasteQueue) {
      if (!entry.deliver) return;
      this.pasteQueue.delete(entry);
      try {
        entry.deliver();
      } catch (error) {
        console.error("[terax] terminal paste failed:", error);
      }
    }
  }

  private sendNativeKeyDown(
    event: KeyboardEvent,
    key: Key,
    utf8?: string,
    fallback?: string,
  ): boolean {
    const model = this.options.model;
    if (!model.nativeInput) return false;
    const action = event.repeat ? KeyAction.REPEAT : KeyAction.PRESS;
    const data = buildKeyEvent(event, key, action, this.kittyFlags(), utf8);
    model.scrollToBottom();
    if (!model.nativeInput({ kind: "key", ...data, fallback })) return true;
    this.cancelOnInterrupt(event);
    if (this.kittyFlags() & KITTY_REPORT_EVENT_TYPES)
      this.pressedKeys.set(event.code, data);
    return true;
  }

  private encodeKeyDown(
    event: KeyboardEvent,
    key: Key,
    utf8?: string,
  ): Uint8Array {
    const flags = this.kittyFlags();
    const action = event.repeat ? KeyAction.REPEAT : KeyAction.PRESS;
    const data = buildKeyEvent(event, key, action, flags, utf8);
    let encoded = this.options.model.encodeKey(data);
    if (encoded.byteLength === 0) return encoded;
    // A press that went out as plain text has no release to report.
    if (encoded[0] === 0x1b) this.pressedKeys.set(event.code, data);
    if (action === KeyAction.PRESS && (flags & KITTY_REPORT_EVENT_TYPES) !== 0)
      encoded = canonicalKittyPress(encoded);
    return encoded;
  }

  private readonly handleKeyUp = (event: KeyboardEvent): void => {
    this.trackOptionKeys(event, false);
    if (event.key === this.lastData) this.lastData = "";
    const waiting = this.pasteKeys.get(event.code);
    if (waiting && !waiting.released) {
      waiting.released = true;
      waiting.mods = keyModifiers(event, this.kittyFlags());
    }
    const pressed = this.pressedKeys.get(event.code);
    if (!pressed) return;
    this.pressedKeys.delete(event.code);
    // The IME may own this keyup, but the application already saw the press.
    const handled = ignoredForIme(event, this.keyContext);
    if (this.options.model.nativeInput) {
      this.options.model.nativeInput({
        kind: "key",
        ...pressed,
        action: KeyAction.RELEASE,
        mods: keyModifiers(event, this.kittyFlags()),
      });
      if (!handled) consume(event);
      return;
    }
    const encoded = this.options.model.encodeKey({
      ...pressed,
      action: KeyAction.RELEASE,
      mods: keyModifiers(event, this.kittyFlags()),
    });
    if (encoded.byteLength > 0) {
      if (!handled) consume(event);
      this.options.onData(encoded);
    }
  };

  /** Applications that track key events must not see a key stay down. */
  private releasePressedKeys(): void {
    for (const waiting of this.pasteKeys.values()) waiting.released = true;
    if (this.pressedKeys.size === 0) return;
    const reports =
      !!this.options.model.nativeInput ||
      (this.kittyFlags() & KITTY_REPORT_EVENT_TYPES) !== 0;
    const pressed = [...this.pressedKeys.values()];
    this.pressedKeys.clear();
    if (!reports || this.disposed) return;
    for (const key of pressed) {
      if (this.options.model.nativeInput) {
        this.options.model.nativeInput({
          kind: "key",
          ...key,
          action: KeyAction.RELEASE,
        });
        continue;
      }
      const encoded = this.options.model.encodeKey({
        ...key,
        action: KeyAction.RELEASE,
      });
      if (encoded.byteLength > 0) this.options.onData(encoded);
    }
  }

  private readonly handleTextInput = (event: InputEvent): void => {
    if (this.composing || event.isComposing) return;
    const { inputType } = event;
    if (event.type === "input") {
      // Some macOS input methods commit text without beforeinput, then
      // send a keyCode 229 keydown that belongs to the IME.
      if (this.isMac && inputType === "insertText" && event.data)
        this.emitText(event.data, "input", true, true, true);
      return;
    }
    if (inputType === "insertFromPaste") {
      this.handlePaste(event);
      return;
    }
    const text =
      inputType === "insertText" || inputType === "insertReplacementText";
    const data = text
      ? event.data
      : (BEFORE_INPUT_BYTES.get(inputType) ?? null);
    if (!data) return;
    consume(event);
    this.emitText(data, "beforeinput", true, true, text);
    this.proxy.arm();
  };

  private readonly handleCompositionStart = (): void => {
    this.lastData = "";
    this.composing = true;
    this.composition = "";
    this.imeAnchor?.begin();
  };

  private readonly handleCompositionUpdate = (
    event: CompositionEvent,
  ): void => {
    this.composition = event.data;
    this.imeAnchor?.update(event.data);
  };

  private readonly handleCompositionEnd = (event: CompositionEvent): void => {
    this.composing = false;
    this.imeAnchor?.end();
    if (event.data) this.emitText(event.data, "composition", true, true, true);
    this.proxy.arm();
  };

  private readonly handlePaste = (event: ClipboardEvent | InputEvent): void => {
    if (event.defaultPrevented) return;
    const text = terminalPasteSnapshot(
      "clipboardData" in event
        ? event.clipboardData?.getData("text/plain")
        : (event.data ?? event.dataTransfer?.getData("text/plain")),
    );
    if (!text) {
      // A picture alone: an empty paste tells the program to look for itself.
      if (
        "clipboardData" in event &&
        event.clipboardData?.types.includes("Files")
      ) {
        consume(event);
        this.deliverPaste("");
      }
      return;
    }
    consume(event);
    this.paste(text);
  };

  private readonly handleFocus = (): void => {
    if (this.options.model.nativeInput)
      this.options.model.nativeInput({ kind: "focus", focused: true });
    else if (this.options.model.modes().focusReporting) {
      this.emitText("\x1b[I", "keydown", false, false);
    }
  };

  private readonly handleBlur = (): void => {
    this.lastData = "";
    this.releasePressedKeys();
    this.mouse?.releaseButtons();
    this.optionKeys = 0;
    this.composing = false;
    this.imeAnchor?.end();
    this.wheel.reset();
    if (this.options.model.nativeInput)
      this.options.model.nativeInput({ kind: "focus", focused: false });
    else if (this.options.model.modes().focusReporting) {
      this.emitText("\x1b[O", "keydown", false, false);
    }
  };

  /** The grid or its font changed under a composition. */
  layoutChanged(): void {
    this.imeAnchor?.refresh();
  }

  private cursorCell(): {
    left: number;
    top: number;
    width: number;
    height: number;
  } | null {
    const cell = this.options.cellSize();
    if (!(cell.width > 0 && cell.height > 0)) return null;
    const cursor = this.options.model.cursor();
    return {
      left: cursor.x * cell.width,
      top: cursor.y * cell.height - (this.options.gridShiftY?.() ?? 0),
      width: cell.width,
      height: cell.height,
    };
  }

  private readonly handleWheel = (event: WheelEvent): void => {
    if (!Number.isFinite(event.deltaY) || event.deltaY === 0) return;
    const { model } = this.options;
    const modes = model.modes();
    const route = wheelRoute({
      mouseTracking: modes.mouseTracking,
      shiftKey: event.shiftKey,
      alternateScreen: modes.alternateScreen,
      alternateScroll:
        modes.alternateScreen && model.mode(MODE_ALTERNATE_SCROLL),
    });
    const lines = wheelLines(
      event.deltaY,
      event.deltaMode,
      this.options.cellSize().height,
      model.rows,
      this.options.scrollSpeed?.() ?? DEFAULT_SCROLL_SPEED,
    );

    if (route === "scrollback") {
      if (model.scrollPosition().history === 0) {
        this.wheel.reset();
        return;
      }
      const whole = this.wheel.push(route, wheelUnits(route, lines));
      if (whole !== 0) model.scrollBy(whole);
      consume(event);
      return;
    }

    consume(event);
    const count = this.wheel.push(
      route,
      wheelUnits(route, lines),
      MAX_WHEEL_REPORTS_PER_EVENT,
    );
    if (count === 0) return;
    const times = Math.abs(count);
    if (route === "arrows") {
      if (model.nativeInput) {
        model.nativeInput({ kind: "arrows", up: count < 0, times });
        return;
      }
      const sequence = cursorKeySequence(
        count < 0 ? "up" : "down",
        model.mode(MODE_CURSOR_KEYS),
      );
      this.emitText(sequence.repeat(times), "keydown", false);
      return;
    }
    this.mouse?.wheel(event, count < 0, times);
  };

  private emitText(
    data: string,
    source: InputSource,
    deduplicate = true,
    scrollToBottom = true,
    editableText = false,
    keyed?: { event: KeyboardEvent; key: Key },
  ): void {
    if (this.disposed) return;
    const now = performance.now();
    // A key or composition may echo through beforeinput and then input.
    // A fresh keydown always starts a new edit, even for the same character.
    if (
      deduplicate &&
      (source === "beforeinput" || source === "input") &&
      this.lastSource !== "input" &&
      this.lastSource !== source &&
      data === this.lastData &&
      now - this.lastDataAt < DUPLICATE_INPUT_WINDOW_MS
    ) {
      this.lastSource = source;
      return;
    }
    // A paste is an independent edit. Never retain it as a possible key echo.
    this.lastData = deduplicate ? data : "";
    this.lastSource = source;
    this.lastDataAt = now;
    if (editableText && this.options.onText?.(data)) return;
    if (
      keyed &&
      this.sendNativeKeyDown(keyed.event, keyed.key, undefined, data)
    )
      return;
    if (scrollToBottom) this.options.model.scrollToBottom();
    let bytes = keyed
      ? this.encodeKeyDown(keyed.event, keyed.key)
      : this.encoder.encode(data);
    // Typed text is never dropped because the encoder had no form for the key.
    if (keyed && bytes.byteLength === 0) bytes = this.encoder.encode(data);
    if (bytes.byteLength > 0) {
      if (source === "paste") this.options.onData(bytes, true);
      else this.options.onData(bytes);
    }
  }
}

/** What an editing command that reaches the input element means to the PTY. */
const BEFORE_INPUT_BYTES: ReadonlyMap<string, string> = new Map([
  ["insertLineBreak", "\r"],
  ["insertParagraph", "\r"],
  ["deleteContentBackward", "\x7f"],
  ["deleteContentForward", "\x1b[3~"],
]);

function consume(event: Event): void {
  event.preventDefault();
  event.stopPropagation();
}
