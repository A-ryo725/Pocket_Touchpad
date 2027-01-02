import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type Modifier = 'primary' | 'ctrl' | 'alt' | 'shift' | 'meta';
export type Os = 'windows' | 'macos';
/** Appearance theme synced with the PC window and mobile/tablet UI. */
export type Theme = 'auto' | 'dark' | 'light';
/** What the phone or tablet is used as. */
export type Mode = 'touchpad' | 'pen' | 'monitor' | 'deck';
/** What a sub-monitor shows: a screen of its own, or the main one. */
export type MonitorKind = 'extend' | 'mirror';
/**
 * The driver that widening the desktop needs. `other`: installed some other
 * way. `unfinished`: PocketPad's install or removal did not get to its end.
 */
export type Driver = 'none' | 'ours' | 'other' | 'unfinished' | 'unsupported';

/** The licence of a piece of software that comes with PocketPad. */
export interface License {
  name: string;
  text: string;
}

export interface Shortcut {
  id: number;
  label: string;
  modifiers: Modifier[];
  /** A `KeyboardEvent.code` name. */
  key: string;
  /** The number of an image the PC keeps. */
  image?: string;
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

export type Join = 'right' | 'below';

export interface KeyButton extends KeyCombo {
  label: string;
  /** Down for as long as it is touched, instead of pressed once. */
  hold: boolean;
  image?: string;
  join?: Join;
}

/** Pastes its text, once. */
export interface TextButton {
  label: string;
  text: string;
  image?: string;
  join?: Join;
}

/** An app of the PC: by `id` as Windows lists it, or by the place of its file. */
export interface App {
  name: string;
  id?: string;
  path?: string;
  /** The button's image is the icon of this app. */
  icon?: boolean;
}

/** Opens its app, once. */
export interface AppButton {
  label: string;
  image?: string;
  join?: Join;
  app: App;
}

export type LayoutTarget = 'next' | number;

/** Switches the active layout of the left-hand device, once. */
export interface LayoutButton {
  label: string;
  image?: string;
  join?: Join;
  layout: LayoutTarget;
}

/** A button of the left-hand device. */
export type DeckButton = KeyButton | TextButton | AppButton | LayoutButton;

/** What one step of the dial does. */
export type Turn =
  | { type: 'scroll' }
  | { type: 'scrollSideways' }
  | { type: 'zoom' }
  | { type: 'keys'; right: KeyCombo; left: KeyCombo };

export type Role = { label: string; image?: string } & Turn;

export interface DeckLayout {
  name: string;
  background?: string;
  dial: Role[];
  dialCenter?: LayoutTarget;
  /** 12, row by row; null where there is no button. */
  buttons: (DeckButton | null)[];
}

/** The layouts of the left-hand device, always 3. */
export interface Deck {
  /** The one the phone shows, from 0. */
  selected: number;
  layouts: DeckLayout[];
}

export interface Hotkey extends KeyCombo {
  enabled: boolean;
}

export interface HotkeyState {
  active: boolean;
  refused: KeyCombo | null;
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
  swipeNavigation: boolean;
  pinchZoom: boolean;
  palmRejection: 'auto' | 'on' | 'off';
  mode: Mode;
  mirrorScreen: boolean;
  monitorKind: MonitorKind;
  /** Where the extra monitor was. Kept by the PC, whatever the window sends. */
  monitorAt: [number, number] | null;
  touchpadBackground?: string;
  penBackground?: string;
  gestures: Gestures;
  shortcuts: Shortcut[];
  deck: Deck;
  preferredIp: string | null;
  openHotkey: Hotkey;
  theme: Theme;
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
  hotkey: HotkeyState;
  launch: Launch;
  display: {
    driver: Driver;
    /** It is being installed or removed. */
    busy: boolean;
    /** Windows has to restart to finish that. */
    restart: boolean;
    /** What came of it, where there is something to say. */
    message: string | null;
  };
}

export const getState = () => invoke<AppState>('get_state');
export const updateSettings = (settings: Settings) =>
  invoke<AppState>('update_settings', { settings });
export const resetShortcuts = () => invoke<AppState>('reset_shortcuts');
export const resetLayout = (index: number) =>
  invoke<AppState>('reset_layout', { index });
export const regenerate = () => invoke<AppState>('regenerate');
export const selectIp = (ip: string | null) => invoke<AppState>('select_ip', { ip });
/** While a key is being read, so that the hotkey reaches the window. */
export const setRecording = (recording: boolean) =>
  invoke<void>('set_recording', { recording });
export const setPaused = (paused: boolean) => invoke<AppState>('set_paused', { paused });
export const setHotkey = (hotkey: Hotkey) => invoke<AppState>('set_hotkey', { hotkey });
export const setAutostart = (on: boolean) => invoke<AppState>('set_autostart', { on });
export const setStartMenu = (on: boolean) => invoke<AppState>('set_start_menu', { on });
export const answerOffer = (autostart: boolean, startMenu: boolean) =>
  invoke<AppState>('answer_offer', { autostart, startMenu });
/** Both wait for the user and for Windows. A refusal comes with its reason. */
export const installDisplay = () => invoke<AppState>('install_display');
export const removeDisplay = () => invoke<AppState>('remove_display');
export const licenses = () => invoke<License[]>('licenses');
/** Keeps a small PNG or WebP, the whole payload, and answers its number. */
export const addImage = (image: Uint8Array) => invoke<string>('add_image', image);
/** A list of numbers where the window cannot use the custom protocol. */
export const getImage = (id: string) => invoke<ArrayBuffer | number[]>('get_image', { id });
/** In no particular order; refused if none could be read. */
export const listApps = () => invoke<App[]>('list_apps');
/** Width and height (u32, Little Endian), then RGBA; it may be smaller than `side`. */
export const appIcon = (app: App, side: number) =>
  invoke<ArrayBuffer | number[]>('app_icon', { app, side });
/** Has Windows ask for a file; null if given up, refused if the file will not do. */
export const chooseApp = () => invoke<App | null>('choose_app');
/** The window has been used, so it is not to close by itself. */
export const touched = () => invoke<void>('touched');
/** Nothing stands in the way of the window closing. */
export const autoHide = () => invoke<void>('auto_hide');
export const onAutoHide = (handler: () => void) => listen('auto-hide', () => handler());
export const onState = (handler: (state: AppState) => void) =>
  listen<AppState>('state', (event) => handler(event.payload));
export const onDeckLayout = (handler: (selected: number) => void) =>
  listen<number>('deck-layout', (event) => handler(event.payload));
