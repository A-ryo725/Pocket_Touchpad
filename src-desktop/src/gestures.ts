import type { GestureAction, GestureName, Gestures, Os, Settings, Shortcut } from './api';
import type { Named } from './editor';
import { format } from './shortcuts';

export interface GestureOptions {
  change(patch: Partial<Settings>): void;
  /** Asks for a key combination; `save` is not called if the user gives up. */
  record(title: string, initial: Named | null, save: (recorded: Named) => void): void;
}

const RECORD = 'record';

const shortcut = ({ label, modifiers, key }: Named): GestureAction => ({
  type: 'shortcut',
  label,
  modifiers,
  key,
});

/** The defaults, as `Gestures::for_os` in `config/gestures.rs` has them. */
function standards(os: Os): GestureAction[] {
  const [taskView, desktop, switcher]: Omit<Named, 'label'>[] =
    os === 'macos'
      ? [
          { modifiers: ['ctrl'], key: 'ArrowUp' },
          { modifiers: [], key: 'F11' },
          { modifiers: ['primary'], key: 'Tab' },
        ]
      : [
          { modifiers: ['meta'], key: 'Tab' },
          { modifiers: ['meta'], key: 'KeyD' },
          { modifiers: ['alt'], key: 'Tab' },
        ];
  return [
    shortcut({ label: 'タスクビュー', ...taskView }),
    shortcut({ label: 'デスクトップ表示', ...desktop }),
    shortcut({ label: 'アプリ切替', ...switcher }),
  ];
}

const same = (a: GestureAction, b: GestureAction) =>
  a.type === 'shortcut' && b.type === 'shortcut'
    ? a.label === b.label && a.key === b.key && a.modifiers.join() === b.modifiers.join()
    : a.type === b.type;

function text(action: GestureAction, os: Os): string {
  if (action.type === 'none') return 'なし';
  if (action.type === 'middleClick') return '中クリック';
  return `${action.label}（${format(action, os)}）`;
}

/** The five rows of what three fingers do. */
export function createGestureSettings(options: GestureOptions) {
  const rows = [...document.querySelectorAll<HTMLSelectElement>('[data-gesture]')].map(
    (select) => ({
      select,
      name: select.dataset.gesture as GestureName,
      title: select.dataset.title!,
      /** What each option but the last stands for. */
      choices: [] as GestureAction[],
      chosen: '',
      listed: '',
    }),
  );
  let gestures: Gestures;

  function assign(name: GestureName, action: GestureAction) {
    options.change({ gestures: { ...gestures, [name]: action } });
  }

  function rebuild(row: (typeof rows)[number], list: Shortcut[], os: Os) {
    const current = gestures[row.name];
    const fixed: GestureAction[] = [{ type: 'none' }, { type: 'middleClick' }, ...standards(os)];
    const registered = list.map(shortcut);
    // One that has left the list, or was recorded here, still has its own line.
    if (![...fixed, ...registered].some((a) => same(a, current))) fixed.push(current);
    row.choices = [...fixed, ...registered];

    const option = (action: GestureAction, at: number) => new Option(text(action, os), String(at));
    const group = document.createElement('optgroup');
    group.label = '登録したショートカット';
    group.append(...registered.map((a, i) => option(a, fixed.length + i)));
    row.select.replaceChildren(
      ...fixed.map(option),
      ...(registered.length ? [group] : []),
      new Option('キーを登録…', RECORD),
    );
    row.chosen = String(row.choices.findIndex((a) => same(a, current)));
  }

  for (const row of rows) {
    row.select.addEventListener('change', () => {
      const { value } = row.select;
      if (value !== RECORD) return assign(row.name, row.choices[Number(value)]!);
      // Shows what is assigned until the dialog says otherwise.
      row.select.value = row.chosen;
      const current = gestures[row.name];
      options.record(
        `${row.title}のキーを登録`,
        current.type === 'shortcut' ? current : null,
        (recorded) => assign(row.name, shortcut(recorded)),
      );
    });
  }

  return {
    show(next: Gestures, list: Shortcut[], os: Os) {
      gestures = next;
      for (const row of rows) {
        // Rebuilt only on a change, so that an open list stays put.
        const listed = JSON.stringify([next[row.name], list, os]);
        if (listed !== row.listed) {
          row.listed = listed;
          rebuild(row, list, os);
        }
        row.select.value = row.chosen;
      }
    },
  };
}
