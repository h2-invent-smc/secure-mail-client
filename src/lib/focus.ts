/** Svelte-Aktion: Fokus beim Anzeigen. Anders als `autofocus` auch dann, wenn
 * gerade ein Knopf den Fokus hat; sonst erreicht Esc den Dialog nicht. */
export const focusNow = (el: HTMLElement) => el.focus();
