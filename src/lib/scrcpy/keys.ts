// Android KeyEvent 键码
export const KEY = {
  HOME: 3,
  BACK: 4,
  DPAD_UP: 19,
  DPAD_DOWN: 20,
  DPAD_LEFT: 21,
  DPAD_RIGHT: 22,
  VOLUME_UP: 24,
  VOLUME_DOWN: 25,
  POWER: 26,
  TAB: 61,
  ENTER: 66,
  DEL: 67,
  PAGE_UP: 92,
  PAGE_DOWN: 93,
  ESCAPE: 111,
  FORWARD_DEL: 112,
  MOVE_HOME: 122,
  MOVE_END: 123,
  APP_SWITCH: 187,
} as const

// 浏览器 KeyboardEvent.key → Android 键码（可打印字符走 INJECT_TEXT）
export const DOM_KEY_MAP: Record<string, number> = {
  Enter: KEY.ENTER,
  Backspace: KEY.DEL,
  Delete: KEY.FORWARD_DEL,
  Tab: KEY.TAB,
  Escape: KEY.BACK,
  ArrowUp: KEY.DPAD_UP,
  ArrowDown: KEY.DPAD_DOWN,
  ArrowLeft: KEY.DPAD_LEFT,
  ArrowRight: KEY.DPAD_RIGHT,
  Home: KEY.MOVE_HOME,
  End: KEY.MOVE_END,
  PageUp: KEY.PAGE_UP,
  PageDown: KEY.PAGE_DOWN,
}
