// Where the web view may open its own context menu. Its page menu offers "Reload", which would
// load the app again and end every session. Its menus over a text field and over selected text
// offer no reload (seen in WebView2) and are the way to cut, copy and paste with the mouse.

const TEXT_FIELD = [
  "textarea:not(:disabled)",
  "input:not([type]):not(:disabled)",
  ...["text", "password", "search", "url", "email", "tel", "number"].map(
    (type) => `input[type="${type}"]:not(:disabled)`,
  ),
  '[contenteditable="true"]',
  '[contenteditable=""]',
].join(", ");

/** Whether the right-click is on text that is selected, where it is drawn. */
function onSelection(x: number, y: number): boolean {
  const selection = getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return false;
  return [...selection.getRangeAt(0).getClientRects()].some(
    (box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom,
  );
}

export function keepsNativeMenu(e: Pick<MouseEvent, "target" | "clientX" | "clientY">): boolean {
  const element =
    e.target instanceof Element
      ? e.target
      : e.target instanceof Node
        ? e.target.parentElement
        : null;
  if (!element) return false;
  return element.closest(TEXT_FIELD) !== null || onSelection(e.clientX, e.clientY);
}
