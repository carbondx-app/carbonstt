/**
 * Replace the children of `list` without losing keyboard focus: it returns to the control with the
 * same `data-key`. If that one is gone or disabled, the list itself gets it, so Tab continues from there.
 */
export function replaceKeepingFocus(list: HTMLElement, ...children: Node[]) {
  const focused = list.contains(document.activeElement) ? (document.activeElement as HTMLElement) : null;
  list.replaceChildren(...children);
  if (!focused || focused === list) return;
  const same = Array.from(list.querySelectorAll<HTMLElement>("[data-key]")).find(
    (el) => el.dataset.key === focused.dataset.key && !el.matches(":disabled"),
  );
  if (!same) list.tabIndex = -1;
  (same ?? list).focus();
}

/** Enable a button that was disabled while it worked, which took the focus away from it. */
export function enableAgain(button: HTMLButtonElement) {
  button.disabled = false;
  if (document.activeElement === document.body) button.focus();
}
