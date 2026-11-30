import { afterEach, describe, expect, test } from "vitest";
import { keepsNativeMenu } from "./context-menu";

afterEach(() => {
  getSelection()!.removeAllRanges();
  document.body.innerHTML = "";
});

const page = (html: string) => {
  document.body.innerHTML = html;
  return document.body.firstElementChild!;
};

const on = (target: EventTarget, x = 0, y = 0) =>
  keepsNativeMenu({ target, clientX: x, clientY: y });

/** Selects what is in `el`, as drawn in one box from 10/10 to 110/30; jsdom draws nothing. */
function select(el: Element) {
  const range = document.createRange();
  range.selectNodeContents(el);
  range.getClientRects = () =>
    [{ left: 10, top: 10, right: 110, bottom: 30 }] as unknown as DOMRectList;
  const selection = getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
  // jsdom hands out a copy of the range
  selection.getRangeAt = () => range;
}

describe("keepsNativeMenu", () => {
  test("a field that takes text keeps it", () => {
    for (const html of [
      "<input>",
      '<input type="text">',
      '<input type="password">',
      '<input type="number">',
      '<input type="search">',
      "<textarea></textarea>",
      '<div contenteditable="true"></div>',
    ]) {
      expect(on(page(html)), html).toBe(true);
    }
    // also for what is inside it
    expect(on(page('<div contenteditable=""><b>x</b></div>').firstElementChild!)).toBe(true);
  });

  test("everything else does not: its menu offers Reload", () => {
    for (const html of [
      "<p>text</p>",
      "<button>Delete</button>",
      '<input type="checkbox">',
      '<input type="radio">',
      '<input type="text" disabled>',
      "<textarea disabled></textarea>",
      "<select></select>",
      '<div contenteditable="false"></div>',
    ]) {
      expect(on(page(html)), html).toBe(false);
    }
    expect(on(document.body)).toBe(false);
    expect(on(window)).toBe(false);
  });

  test("selected text keeps it, where it is drawn", () => {
    const line = page("<p>a line of a report</p>");
    expect(on(line, 20, 20)).toBe(false);
    select(line);
    expect(on(line, 20, 20)).toBe(true);
    expect(on(line.firstChild!, 20, 20)).toBe(true);
    // beside the selection the menu is the page's
    expect(on(line, 200, 20)).toBe(false);
    expect(on(document.body, 20, 200)).toBe(false);
  });

  test("an empty selection keeps nothing", () => {
    const line = page("<p>text</p>");
    const range = document.createRange();
    range.setStart(line.firstChild!, 1);
    range.getClientRects = () =>
      [{ left: 0, top: 0, right: 100, bottom: 100 }] as unknown as DOMRectList;
    const selection = getSelection()!;
    selection.addRange(range);
    selection.getRangeAt = () => range;
    expect(on(line, 20, 20)).toBe(false);
  });
});
