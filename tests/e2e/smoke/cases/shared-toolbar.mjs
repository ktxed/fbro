import fs from "node:fs";
import assert from "node:assert/strict";
import { backendPath, hostPath } from "../config.mjs";
import { clickEntry, goToPanelPath, pressWindowKey, reloadBrowserApp, setTextInputValue } from "../browser.mjs";
import { waitFor } from "../wait.mjs";

export async function runSharedToolbarFlow(browser, observer) {
  const originalPath = observer.state.panels.left.path;
  const folder = backendPath("a", "shared-toolbar-fixture");
  const originalScheme = observer.state.settings.general.colorScheme;
  const originalFontSize = await browser.execute(() => parseFloat(getComputedStyle(document.body).fontSize));
  const previous = observer.state.settings.general.toolbar;
  const classic = observer.state.settings.general.showButtonBar;
  const modifier = await browser.execute(() => navigator.platform.startsWith("Mac")) ? { meta: true } : { ctrl: true };
  const row = () => observer.state.settings.general.toolbar;
  const set = (value) => observer.sendIntent("SetGeneralOption", undefined, { key: "toolbar", value });
  const open = async () => {
    await pressWindowKey(browser, ",", modifier);
    await browser.$('[data-testid="settings-tab-toolbar"]').waitForDisplayed({ timeout: 4000 });
    await browser.$('[data-testid="settings-tab-toolbar"]').click();
  };
  const placement = async (value) => {
    await browser.$(`[data-testid="toolbar-${value}"]`).click();
  };
  const toolbarTab = '[data-testid="settings-tab-toolbar"]';
  const menuSelector = '[data-testid="toolbar-context-menu"]';
  const menuItem = '[data-testid="toolbar-menu-settings"]';
  const panel = '[data-testid="panel-left"]';
  const expectFocus = (selector) => waitFor(() => browser.execute(
    (selector) => document.activeElement?.matches(selector), selector,
  ), { label: `focus on ${selector}` });
  const openMenu = async (selector) => {
    await browser.$(selector).click({ button: "right" });
    await browser.$(menuSelector).waitForDisplayed();
    await expectFocus(menuSelector);
    if (await browser.$(menuItem).getText() !== "Settings") throw new Error("Missing Settings menu entry");
  };
  const closeSettingsFromMenu = async () => {
    await browser.$(`${toolbarTab}[aria-selected="true"]`).waitForDisplayed();
    await browser.$(menuSelector).waitForDisplayed({ reverse: true });
    await expectFocus(toolbarTab);
    await browser.keys("Escape");
    await expectFocus(panel);
  };
  try {
    fs.mkdirSync(hostPath(folder), { recursive: true });
    fs.writeFileSync(hostPath(folder) + "/sample.txt", "Toolbar sample");
    await goToPanelPath(browser, observer, "left", folder);
    await open();
    await placement("top");
    await setTextInputValue(browser, '[aria-label="Search actions"]', "app.settings");
    await browser.$('.toolbar-settings__list button').click();
    await browser.keys("Escape");
    if (row().placement !== previous.placement || row().items.length !== previous.items.length) {
      throw new Error("Cancelled draft modified saved settings");
    }
    await open();
    await placement("top");
    if (!await browser.$('[data-testid="toolbar-label"]').getProperty("readOnly")) {
      throw new Error("Built-in title is editable");
    }
    await browser.$('[data-testid="toolbar-show-label"]').click();
    await browser.$('[data-testid="toolbar-apply"]').click();
    await waitFor(() => row().items[0].showLabel, { label: "show command title" });
    await browser.keys("Escape");
    await reloadBrowserApp(browser, "shared toolbar");
    await waitFor(() => browser.execute(() => {
      const bar = document.querySelector(".shared-toolbar");
      return bar?.nextElementSibling?.matches(".layout") && bar.querySelector("button")?.textContent.trim();
    }), { label: "top placement and label survive reload" });
    await clickEntry(browser, "left", "sample.txt");
    await openMenu(".shared-toolbar button");
    await pressWindowKey(browser, ",", modifier);
    await expectFocus(menuSelector);
    await browser.keys("Escape");
    await browser.$(menuSelector).waitForDisplayed({ reverse: true });
    await expectFocus(panel);
    await openMenu(".shared-toolbar button");
    await browser.keys("Enter");
    await closeSettingsFromMenu();
    await browser.$('.shared-toolbar button[aria-label="ZIP"]').click();
    await browser.$('[data-testid="bro-dialog"] input[type="number"]').waitForDisplayed({ timeout: 10000 });
    if ((await browser.$$('[data-testid="bro-option"]')).length !== 1) throw new Error("Bro pin did not restrict options");
    await browser.keys("Escape");
    observer.sendIntent("SetGeneralOption", undefined, { key: "colorScheme", value: "daylight" });
    await open();
    await placement("bottom");
    await browser.$('[data-testid="toolbar-add"]').click();
    await setTextInputValue(browser, '[data-testid="toolbar-path"]', "/usr/bin/true");
    await browser.$('[data-testid="toolbar-apply"]').click();
    await waitFor(() => row().items.at(-1).label === "true", { label: "program label from filename" });
    await open();
    await browser.$('.toolbar-settings__list [role="option"]:last-child').click();
    await browser.$('[aria-label="Move up"]').click();
    await waitFor(() => browser.execute(() =>
      document.querySelector('[role="option"]:nth-last-child(2)')?.title === "/usr/bin/true"),
      { label: "move program in draft" });
    await browser.$('[aria-label="Remove"]').click();
    await browser.$('[data-testid="toolbar-apply"]').click();
    await waitFor(() => !row().items.some(item => item.kind === "program"), { label: "remove program" });
    await waitFor(() => browser.execute(() => {
      const bar = document.querySelector(".shared-toolbar");
      return bar?.nextElementSibling?.matches(".toolbar") && document.querySelectorAll(".shared-toolbar").length === 1;
    }), { label: "one shared toolbar above the classic bar" });
    await openMenu(".toolbar [data-command-id='file.view']");
    await browser.$(".context-menu__overlay").click();
    await browser.$(menuSelector).waitForDisplayed({ reverse: true });
    await expectFocus(panel);
    await openMenu(".toolbar [data-command-id='file.view']");
    await browser.$(menuItem).click();
    await closeSettingsFromMenu();
    const path = originalPath;
    set({ placement: "bottom", appearance: "perButton", items: [
      { kind: "command", id: "app.settings", showLabel: false },
      { kind: "bookmark", path, label: "Toolbar fixture", showLabel: false },
      { kind: "bro", id: "native:missing", label: "Missing Bro", showLabel: true },
    ] });
    await waitFor(() => browser.execute((path) => {
      const buttons = document.querySelectorAll(".shared-toolbar button");
      return buttons[1]?.title.includes(path) && buttons[1]?.textContent === "";
    }, path), { label: "icon-only bookmark exposes its complete path" });
    for (const [scheme, size] of [["fbro-dark", 13], ["daylight", 20]]) {
      observer.sendIntent("SetGeneralOption", undefined, { key: "colorScheme", value: scheme });
      observer.sendIntent("SetFontSize", undefined, { value: size });
      await waitFor(() => browser.execute((scheme, size) =>
        document.querySelector(".app")?.dataset.colorScheme === scheme &&
        parseFloat(getComputedStyle(document.body).fontSize) === size, scheme, size),
      { label: `${scheme} at ${size}px` });
      const { iconHeight, labeledHeight, labelSize } = await browser.execute(() => {
        const icon = document.querySelector('.shared-toolbar button[aria-label="Toolbar fixture"]');
        const labeled = document.querySelector('.shared-toolbar button[aria-label="Missing Bro"]');
        return {
          iconHeight: icon.getBoundingClientRect().height,
          labeledHeight: labeled.getBoundingClientRect().height,
          labelSize: parseFloat(getComputedStyle(labeled.querySelector("span")).fontSize),
        };
      });
      assert.equal(labeledHeight, iconHeight, `toolbar button heights in ${scheme} at ${size}px`);
      assert.ok(labelSize < size, `toolbar labels use smaller text at ${size}px`);
    }
    observer.sendIntent("SetFontSize", undefined, { value: originalFontSize });
    await browser.$('.shared-toolbar button[aria-label="Missing Bro"]').click();
    await waitFor(() => browser.execute(() => document.body.textContent.includes("unavailable for this selection")),
      { label: "missing Bro cannot launch another processor" });
    await browser.keys("Escape");
    await pressWindowKey(browser, "p", { ...modifier, shift: true });
    await setTextInputValue(browser, ".command-palette__input", "Toolbar fixture");
    await browser.keys("Enter");
    await observer.waitForPanelPath("left", path);
    await browser.$(".shared-toolbar button").click();
    await browser.$('[data-testid="settings-tab-toolbar"]').waitForDisplayed();
    await browser.$('[data-testid="settings-tab-toolbar"]').click();
    await placement("hidden");
    await browser.$('[data-testid="toolbar-apply"]').click();
    await waitFor(() => browser.execute(() => !document.querySelector(".shared-toolbar") && !!document.querySelector(".toolbar")),
      { label: "independent toolbar visibility" });
    if (observer.state.settings.general.showButtonBar !== classic) throw new Error("Classic bar changed");
  } finally {
    await browser.keys("Escape");
    if (previous) set(previous);
    observer.sendIntent("SetGeneralOption", undefined, { key: "colorScheme", value: originalScheme });
    observer.sendIntent("SetFontSize", undefined, { value: originalFontSize });
    await goToPanelPath(browser, observer, "left", originalPath);
    fs.rmSync(hostPath(folder), { recursive: true, force: true });
  }
}
