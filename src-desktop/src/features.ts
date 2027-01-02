/**
 * タッチパッドのショートカットボタン機能を有効にするか。
 * 現在は廃止扱い（将来の再有効化に備えてコードと設定互換性は保持）。
 * 再有効化する場合は `true` に戻し、`src-mobile/src/ui.ts` と
 * `src-tauri/src/config/mod.rs` の `TOUCHPAD_SHORTCUTS_ENABLED` も `true` にする。
 */
export const TOUCHPAD_SHORTCUTS_ENABLED = false;
