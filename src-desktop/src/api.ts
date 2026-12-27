import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Modifier = 'primary' | 'ctrl' | 'alt' | 'shift' | 'meta';
export type Os = 'windows' | 'macos';
/** What the phone or tablet is used as. */
export type Mode = 'touchpad' | 'pen' | 'monitor';

export interface Shortcut {
  id: number;
  label: string;
  modifiers: Modifier[];
  /** A `KeyboardEvent.code` name. */
  key: string;
}

export type GestureAction =
  | { type: 'none' }
  | { type: 'middleClick' }
  | { type: 'shortcut'; label: string; modifiers: Modifier[]; key: string };

export type GestureName = 'swipeUp' | 'swipeDown' | 'swipeLeft' | 'swipeRight' | 'tap';
/** What three fingers do. */
export type Gestures = Record<GestureName, GestureAction>;

export interface KeyCombo {
  modifiers: Modifier[];
  /** A `KeyboardEvent.code` name. */
  key: string;
}

export interface Hotkey extends KeyCombo {
  enabled: boolean;
}

/** What a global hotkey is for. */
export type Role = 'pause' | 'open';

export interface HotkeyState {
  active: boolean;
  refused: KeyCombo | null;
  /** Refused for being the other hotkey's. */
  clash: boolean;
}

export interface Settings {
  pointerSpeed: number;
  acceleration: number;
  scrollSpeed: number;
  naturalScroll: boolean;
  tapClick: boolean;
  dragLock: boolean;
  showButtons: boolean;
  showShortcutBar: boolean;
  shortcutBarPosition: 'top' | 'bottom';
  orientation: 'auto' | 'portrait' | 'landscape';
  haptics: boolean;
  swipeNavigation: boolean;
  pinchZoom: boolean;
  palmRejection: 'auto' | 'on' | 'off';
  mode: Mode;
  mirrorScreen: boolean;
  gestures: Gestures;
  shortcuts: Shortcut[];
  preferredIp: string | null;
  pauseHotkey: Hotkey;
  openHotkey: Hotkey;
  /** The offer of the first run has been answered. */
  startOffered: boolean;
}

export interface Candidate {
  ip: string;
  name: string;
  isVirtual: boolean;
}

/** Starting without a mouse, as Windows holds it. */
export interface Launch {
  /** `blocked`: registered, but turned off in Windows. */
  autostart: 'off' | 'on' | 'blocked';
  startMenu: boolean;
  /** Run from the temporary folder, from which nothing is registered. */
  temporary: boolean;
  /** The question of the first run is still to be asked. */
  offer: boolean;
}

export interface AppState {
  url: string | null;
  qrSvg: string | null;
  ip: string | null;
  candidates: Candidate[];
  problem: { title: string; detail: string } | null;
  settings: Settings;
  status: {
    connected: boolean;
    paused: boolean;
    rttMedianMs: number | null;
    rttP95Ms: number | null;
    /** Input frames a second. */
    receiveRate: number;
    pageReached: boolean;
    phoneSeen: boolean;
    /** Why the tablet cannot be shown the screen, if it is to be. */
    screenProblem: string | null;
  };
  os: Os;
  notices: string[];
  hotkeys: Record<Role, HotkeyState>;
  launch: Launch;
}

export const getState = () => invoke<AppState>('get_state');
export const updateSettings = (settings: Settings) =>
  invoke<AppState>('update_settings', { settings });
export const resetShortcuts = () => invoke<AppState>('reset_shortcuts');
export const regenerate = () => invoke<AppState>('regenerate');
export const selectIp = (ip: string | null) => invoke<AppState>('select_ip', { ip });
/** While a key is being read, so that the hotkeys reach the window. */
export const setRecording = (recording: boolean) =>
  invoke<void>('set_recording', { recording });
export const setPaused = (paused: boolean) => invoke<AppState>('set_paused', { paused });
export const setHotkey = (role: Role, hotkey: Hotkey) =>
  invoke<AppState>('set_hotkey', { role, hotkey });
export const setAutostart = (on: boolean) => invoke<AppState>('set_autostart', { on });
export const setStartMenu = (on: boolean) => invoke<AppState>('set_start_menu', { on });
export const answerOffer = (autostart: boolean, startMenu: boolean) =>
  invoke<AppState>('answer_offer', { autostart, startMenu });
/** The window has been used, so it is not to close by itself. */
export const touched = () => invoke<void>('touched');
/** Nothing stands in the way of the window closing. */
export const autoHide = () => invoke<void>('auto_hide');
export const onAutoHide = (handler: () => void) => listen('auto-hide', () => handler());
export const onState = (handler: (state: AppState) => void) =>
  listen<AppState>('state', (event) => handler(event.payload));
