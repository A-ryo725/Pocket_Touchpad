/**
 * The tabs at the left, as Windows Settings has them: `main` shows the panel of
 * one of them at a time.
 */
export function createTabs(): void {
  const list = document.getElementById('tabs')!;
  const tabs = [...list.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
  const main = document.querySelector('main')!;

  function select(chosen: HTMLButtonElement) {
    // Pressed again, it must not lose the place in what is shown.
    if (chosen.getAttribute('aria-selected') === 'true') return;
    for (const tab of tabs) {
      const on = tab === chosen;
      tab.setAttribute('aria-selected', String(on));
      // Tab goes to the selected one only, and from there into its panel.
      tab.tabIndex = on ? 0 : -1;
      document.getElementById(tab.getAttribute('aria-controls')!)!.hidden = !on;
    }
    main.scrollTop = 0;
  }

  for (const tab of tabs) tab.addEventListener('click', () => select(tab));

  list.addEventListener('keydown', (event) => {
    // Alt and an arrow is the browser's way back, not ours.
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const at = tabs.indexOf(event.target as HTMLButtonElement);
    const to: Record<string, number> = {
      ArrowUp: at - 1,
      ArrowLeft: at - 1,
      ArrowDown: at + 1,
      ArrowRight: at + 1,
      Home: 0,
      End: tabs.length - 1,
    };
    if (at < 0 || !(event.key in to)) return;
    event.preventDefault();
    const next = tabs[(to[event.key]! + tabs.length) % tabs.length]!;
    next.focus();
    select(next);
  });
}
