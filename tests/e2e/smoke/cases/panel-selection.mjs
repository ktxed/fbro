import fs from "node:fs";
import path from "node:path";
import { backendPath, hostPath } from "../config.mjs";
import { clickEntry, expectPanelListingFocus, goToPanelPath } from "../browser.mjs";
import { waitFor } from "../wait.mjs";
import { expectModalFocus } from "./modal-focus.mjs";

// Changing Space back to size-only on the first folder breaks this flow.
// The small fixtures keep size assertions exact without timing a running scan.
export async function runPanelSelectionFlow(browser, observer) {
  // Prior GUI actions do not broadcast patches to this observer connection.
  // Capture fresh backend state so cleanup restores the actual opener mode.
  await refreshPanelState(observer);
  const restoreFocus = observer.state.focus;
  const restorePanels = ["left", "right"].map(id => {
    const { path, viewMode, showHidden } = observer.state.panels[id];
    return { id, path, viewMode, showHidden };
  });
  await browser.execute(() => {
    window.__panelSelectionIntents = [];
    window.__panelSelectionOriginalSend = WebSocket.prototype.send;
    WebSocket.prototype.send = function(data) {
      if (typeof data === "string") {
        const message = JSON.parse(data);
        if (message.type === "Intent" && ["ToggleSelection", "ToggleDirectorySizes", "CalculateSize", "CancelSizeCalculation",
          "SetPanelViewMode", "ToggleHidden", "SwitchFocus"].includes(message.name)) {
          window.__panelSelectionIntents.push(message);
          if (window.__rejectNextGrid && message.name === "SetPanelViewMode" && message.args.mode === "grid") {
            delete window.__rejectNextGrid;
            this.dispatchEvent(new MessageEvent("message", { data: JSON.stringify({
              type: "Error", code: "InvalidIntent", recoverable: true, timestamp: Date.now(),
              message: "Grid view is not available for this source",
            }) }));
            return;
          }
        }
      }
      return window.__panelSelectionOriginalSend.call(this, data);
    };
  });
  try {
    const rightDirectory = backendPath("a", "src", "panel-selection-smoke", "right");
    createSizeFixtures(rightDirectory);
    const dotfile = ".panel-hidden.txt";
    fs.writeFileSync(hostPath(path.posix.join(rightDirectory, dotfile)), "hidden");
    await goToPanelPath(browser, observer, "right", rightDirectory);
    await observer.waitForAllEntries("right", ["alpha", "beta", "zero", "file.txt"]);
    await setViewMode(browser, observer, "list", "right");
    await setShowHidden(browser, observer, "right", false);

    for (const mode of ["list", "grid"]) {
      const directory = backendPath("a", "src", "panel-selection-smoke", mode);
      createSizeFixtures(directory);
      await goToPanelPath(browser, observer, "left", directory);
      await observer.waitForAllEntries("left", ["alpha", "beta", "zero", "file.txt"]);
      await setViewMode(browser, observer, mode);
      await clearSelection(observer);

      await clickEntry(browser, "left", "alpha");
      await refreshPanelState(observer);
      const cursor = observer.state.panels.left.cursor;
      await browser.keys("Space");
      await expectSelection(observer, ["alpha"]);
      await expectSize(observer, "alpha", 11);
      await expectListingFocus(browser);
      if (observer.state.panels.left.cursor !== cursor) throw new Error(`${mode}: Space moved the folder cursor`);
      if (mode === "list") {
        await verifyInactiveViewControls(browser, observer, cursor);
        await verifyEyeAndKeyboardView(browser, observer, dotfile);
        await verifyInactiveCalculator(browser, observer, rightDirectory);
      }

      await clickEntry(browser, "left", "file.txt");
      await browser.keys("Space");
      await expectSelection(observer, ["alpha", "file.txt"]);
      await browser.keys("Space");
      await expectSelection(observer, ["alpha"]);

      // The selected folder is the copy target even though the cursor is a file.
      await browser.keys("F5");
      await expectModalFocus(browser, '[data-command-id="file.copy.confirm"]', "selected folder copy focus");
      const summary = await browser.$('[data-testid="operation-dialog"] .modal__summary strong');
      if (await summary.getText() !== "alpha") throw new Error(`${mode}: Copy did not target the selected folder`);
      if (mode === "list") await verifyCoveredViewControls(browser);
      const intentCount = await selectionIntentCount(browser);
      await browser.execute(() => {
        document.querySelector('[data-testid="panel-left"]').dispatchEvent(new KeyboardEvent("keydown", {
          key: " ", code: "Space", bubbles: true, cancelable: true,
        }));
      });
      await browser.execute(() => document.querySelector('[data-testid="copy-destination-name-input"]').focus());
      await browser.keys("Space");
      if (!(await browser.$('[data-testid="copy-destination-name-input"]').getValue()).includes(" ")) {
        throw new Error(`${mode}: copy input did not own Space`);
      }
      if (await selectionIntentCount(browser) !== intentCount) throw new Error(`${mode}: covered panel/input sent a Space intent`);
      await browser.execute(() => document.querySelector('[data-command-id="file.copy.cancel"]').focus());
      await browser.keys("Space");
      await browser.$('[data-testid="operation-dialog"]').waitForDisplayed({ timeout: 10_000, reverse: true });
      await expectListingFocus(browser);
      await expectSelection(observer, ["alpha"]);

      await clickEntry(browser, "left", "alpha");
      await verifyRepeatedSpace(browser);
      fs.writeFileSync(hostPath(path.posix.join(directory, "alpha", "payload.txt")), "updated");
      await browser.keys("Space");
      await expectSelection(observer, []);
      await browser.keys("Space");
      await expectSelection(observer, ["alpha"]);
      await expectSize(observer, "alpha", 11);

      await shiftSpace(browser);
      await expectSize(observer, "alpha", 7);
      await expectSelection(observer, ["alpha"]);
      if (observer.state.panels.left.entries.find(entry => entry.name === "beta").size != null) {
        throw new Error(`${mode}: selected-folder Shift+Space also sized unselected beta`);
      }
      await clearSelection(observer);
      await shiftSpace(browser);
      await expectSize(observer, "beta", 4);
      await expectSize(observer, "zero", 0);
      await expectSelection(observer, []);
      await expectListingFocus(browser);

      // Zero is a known size, so selecting an empty folder must reuse it too.
      fs.writeFileSync(hostPath(path.posix.join(directory, "zero", "payload.txt")), "filled");
      await clickEntry(browser, "left", "zero");
      await browser.keys("Space");
      await expectSelection(observer, ["zero"]);
      await expectSize(observer, "zero", 0);
      await shiftSpace(browser);
      await expectSize(observer, "zero", 6);
      await expectSelection(observer, ["zero"]);
      await clearSelection(observer);
    }
    const intents = await browser.execute(() => window.__panelSelectionIntents);
    if (!intents.some(intent => intent.name === "ToggleSelection" && intent.scope === "left" && intent.args.calculateSize === true)
      || !intents.some(intent => intent.name === "ToggleDirectorySizes" && intent.scope === "left")) {
      throw new Error(`Space commands did not target the resolved panel: ${JSON.stringify(intents)}`);
    }
  } finally {
    await browser.execute(() => {
      WebSocket.prototype.send = window.__panelSelectionOriginalSend;
      delete window.__panelSelectionOriginalSend;
      delete window.__panelSelectionIntents;
      delete window.__rejectNextGrid;
    });
    const copyDialog = await browser.$('[data-testid="operation-dialog"]');
    if (await copyDialog.isDisplayed()) {
      await browser.keys("Escape");
      await copyDialog.waitForDisplayed({ timeout: 10_000, reverse: true });
    }
    for (const saved of restorePanels) {
      await goToPanelPath(browser, observer, saved.id, saved.path);
      await setViewMode(browser, observer, saved.viewMode, saved.id);
      await setShowHidden(browser, observer, saved.id, saved.showHidden);
    }
    await focusListing(browser, restoreFocus);
  }
}

function createSizeFixtures(directory) {
  for (const name of ["alpha", "beta", "zero"]) {
    fs.mkdirSync(hostPath(path.posix.join(directory, name)), { recursive: true });
  }
  fs.writeFileSync(hostPath(path.posix.join(directory, "alpha", "payload.txt")), "alpha bytes");
  fs.writeFileSync(hostPath(path.posix.join(directory, "beta", "payload.txt")), "beta");
  fs.writeFileSync(hostPath(path.posix.join(directory, "file.txt")), "file");
  fs.rmSync(hostPath(path.posix.join(directory, "zero", "payload.txt")), { force: true });
}

async function verifyInactiveViewControls(browser, observer, cursor) {
  const right = '[data-testid="panel-right"]';
  const grid = await browser.$(right + ' [data-testid="panel-view-grid"]');
  const start = await selectionIntentCount(browser);
  await grid.click();
  await expectControlState(grid, "aria-pressed", true, "right grid confirmed by backend");
  await grid.click();
  await expectListingFocus(browser);
  const view = await expectScopedAction(browser, start, "SetPanelViewMode", "right");
  if (view.args.mode !== "grid") throw new Error(JSON.stringify(view));

  await expectViewMode(browser, "right", "grid");
  const list = await browser.$(right + ' [data-testid="panel-view-list"]');
  const listStart = await selectionIntentCount(browser);
  await list.click();
  await expectControlState(list, "aria-pressed", true, "right list confirmed by backend");
  await expectViewMode(browser, "right", "list");
  await expectScopedAction(browser, listStart, "SetPanelViewMode", "right");
  // Simulate a capability change between the click and the backend check.
  // The real driver's rejection is separately exercised in the ZIP flow.
  const rejected = await selectionIntentCount(browser);
  await browser.execute(() => { window.__rejectNextGrid = true; });
  await grid.click();
  await expectScopedAction(browser, rejected, "SetPanelViewMode", "right");
  await expectViewMode(browser, "right", "list");
  if (await grid.getAttribute("aria-pressed") !== "false" || await list.getAttribute("aria-pressed") !== "true") {
    throw new Error("A rejected Grid request changed the selected view");
  }
  await expectListingFocus(browser);
  await expectSelection(observer, ["alpha"]);
  if (observer.state.focus !== "left" || observer.state.panels.left.cursor !== cursor
    || observer.state.panels.left.viewMode !== "list") {
    throw new Error("Right view changes affected the left cursor, focus or view");
  }
}

async function verifyEyeAndKeyboardView(browser, observer, dotfile) {
  const right = '[data-testid="panel-right"]';
  const eye = await browser.$(`${right} [data-testid="panel-show-hidden"]`);
  const dotEntry = `${right} [data-entry-name="${dotfile}"]`;
  const filter = '[data-testid="panel-left"] .panel__filter-input';
  const leftHidden = observer.state.panels.left.showHidden;
  await expectControlState(eye, "aria-pressed", false, "right hidden files off initially");
  await browser.keys("f");
  await waitFor(() => browser.execute(selector => document.activeElement?.matches(selector), filter),
    { label: "left filter owns focus" });
  const start = await selectionIntentCount(browser);
  await eye.click();
  await expectControlState(eye, "aria-pressed", true, "right hidden files enabled by widget");
  await expectDotfile(browser, observer, dotEntry, dotfile, true);
  await expectScopedAction(browser, start, "ToggleHidden", "right");
  if (!await browser.execute(selector => document.activeElement?.matches(selector), filter)) {
    throw new Error("Right Eye moved focus away from the left filter input");
  }
  if (observer.state.panels.left.showHidden !== leftHidden || observer.state.focus !== "left") {
    throw new Error("Right Eye changed the left hidden flag or panel focus");
  }
  await browser.keys("Escape");
  await expectListingFocus(browser);

  await focusListing(browser, "right");
  const hiddenShortcut = await selectionIntentCount(browser);
  await browser.keys(".");
  await expectControlState(eye, "aria-pressed", false, "right hidden files disabled by keyboard");
  await expectDotfile(browser, observer, dotEntry, dotfile, false);
  await expectScopedAction(browser, hiddenShortcut, "ToggleHidden", "right");
  const grid = await browser.$(`${right} [data-testid="panel-view-grid"]`);
  const list = await browser.$(`${right} [data-testid="panel-view-list"]`);
  const gridShortcut = await selectionIntentCount(browser);
  await browser.keys("g");
  await expectViewMode(browser, "right", "grid");
  await expectControlState(grid, "aria-pressed", true, "right Grid selected by keyboard");
  await expectControlState(list, "aria-pressed", false, "right List deselected by keyboard");
  await expectScopedAction(browser, gridShortcut, "SetPanelViewMode", "right");
  await browser.keys("g");
  await expectViewMode(browser, "right", "list");
  await expectControlState(list, "aria-pressed", true, "right List selected by keyboard");
  await expectControlState(grid, "aria-pressed", false, "right Grid deselected by keyboard");
}

async function verifyInactiveCalculator(browser, observer, directory) {
  const right = '[data-testid="panel-right"]';
  const calculator = await browser.$(`${right} [data-testid="panel-folder-sizes"]`);
  const alpha = await clickEntry(browser, "right", "alpha");
  // Mark without starting a scan. As in tabs.mjs, WebKit on Wayland
  // leaves the right button held after a native WebDriver right click.
  await browser.execute(row => row.dispatchEvent(new MouseEvent("contextmenu", {
    button: 2, bubbles: true, cancelable: true,
  })), alpha);
  await expectSelection(observer, ["alpha"], "right");
  await focusListing(browser, "left");
  const before = observer.state.panels.left;

  const selected = await selectionIntentCount(browser);
  await calculator.click();
  await expectSize(observer, "alpha", 11, "right");
  await expectScopedAction(browser, selected, "ToggleDirectorySizes", "right");
  const unselectedSizes = observer.state.panels.right.entries.filter(entry => ["beta", "zero"].includes(entry.name));
  if (unselectedSizes.some(entry => entry.size != null)) {
    throw new Error("Right calculator sized an unselected folder");
  }

  await (await browser.$(`${right} .panel__selection-clear`)).click();
  await expectSelection(observer, [], "right");
  await focusListing(browser, "left");
  const allFolders = await selectionIntentCount(browser);
  await calculator.click();
  await expectSize(observer, "beta", 4, "right");
  await expectSize(observer, "zero", 0, "right");
  await expectControlState(calculator, "aria-busy", false, "right calculator finished");
  await expectScopedAction(browser, allFolders, "ToggleDirectorySizes", "right");
  await expectListingFocus(browser);
  await expectSelection(observer, ["alpha"]);
  const after = observer.state.panels.left;
  if (after.cursor !== before.cursor || after.entries.some((entry, index) => entry.size !== before.entries[index]?.size)
      || observer.state.focus !== "left") {
    throw new Error("Right calculator changed the left cursor, sizes or focus");
  }

  fs.writeFileSync(hostPath(path.posix.join(directory, "alpha", "payload.txt")), "updated");
  await focusListing(browser, "right");
  const key = await selectionIntentCount(browser);
  await shiftSpace(browser);
  await expectSize(observer, "alpha", 7, "right");
  await expectControlState(calculator, "aria-busy", false, "right calculator finished after shortcut");
  await expectScopedAction(browser, key, "ToggleDirectorySizes", "right");
  await focusListing(browser, "left");
}

async function verifyCoveredViewControls(browser) {
  const before = await selectionIntentCount(browser);
  const disabled = await browser.execute(() => {
    const right = document.querySelector('[data-testid="panel-right"]');
    return ["panel-view-list", "panel-view-grid", "panel-show-hidden", "panel-folder-sizes"].every(id => {
      const control = right.querySelector(`[data-testid="${id}"]`);
      control?.click();
      return control?.disabled;
    });
  });
  if (!disabled || await selectionIntentCount(browser) !== before) {
    throw new Error("Covered right panel allowed a source bar action");
  }
  await expectModalFocus(browser, '[data-command-id="file.copy.confirm"]', "panel controls preserve copy modal focus");
}

async function expectScopedAction(browser, start, name, panelId) {
  const sent = await browser.execute(n => window.__panelSelectionIntents.slice(n), start);
  if (sent.length !== 1 || sent[0].name !== name || sent[0].scope !== panelId) {
    throw new Error(`Expected one ${name} for ${panelId}, got ${JSON.stringify(sent)}`);
  }
  return sent[0];
}

async function expectDotfile(browser, observer, selector, name, visible) {
  await expectPanelSnapshot(observer, "right", async panel => panel.showHidden === visible && panel.status === "ready"
    && panel.entries.some(entry => entry.name === name) === visible
    && await browser.execute(selector => !!document.querySelector(selector), selector) === visible,
  `right dotfile ${visible ? "shown" : "hidden"} after rescan`);
}

async function expectControlState(control, attribute, value, label) {
  await waitFor(async () => await control.getAttribute(attribute) === String(value), { label });
}

async function refreshPanelState(observer) {
  const from = observer.messages.length;
  observer.sendIntent("RequestStateSnapshot");
  await waitFor(() => observer.messages.slice(from).some(message => message.type === "StateSnapshot"),
    { label: "fresh selection smoke panel state" });
}

async function focusListing(browser, panelId) {
  await browser.execute(id => document.querySelector(`[data-testid="panel-${id}"]`)?.focus(), panelId);
  await expectPanelListingFocus(browser, panelId, `${panelId} listing takes focus`);
  await waitFor(() => browser.execute(id => document.querySelector(`[data-testid="panel-${id}"]`)
    ?.classList.contains("panel--focused"), panelId), { label: `${panelId} is active` });
}

async function setViewMode(browser, observer, mode, panelId = "left") {
  await focusListing(browser, panelId);
  await refreshPanelState(observer);
  if (observer.state.panels[panelId].viewMode !== mode) await browser.keys("g");
  await expectViewMode(browser, panelId, mode);
}

async function setShowHidden(browser, observer, panelId, visible) {
  await refreshPanelState(observer);
  if (observer.state.panels[panelId].showHidden === visible) return;
  await browser.keys(".");
  await expectPanelSnapshot(observer, panelId, panel => panel.showHidden === visible && panel.status === "ready",
    `${panelId} hidden files ${visible ? "shown" : "hidden"}`);
}

async function expectViewMode(browser, panelId, mode) {
  await waitFor(() => browser.execute((id, mode) => {
    const list = document.querySelector(`[data-testid="panel-${id}"] .panel__list`);
    return !!list && list.classList.contains("panel__list--grid") === (mode === "grid");
  }, panelId, mode), { label: `${panelId} listing in ${mode} view` });
}

async function clearSelection(observer) {
  observer.sendIntent("ClearSelection", "left");
  await expectSelection(observer, []);
}

async function expectSelection(observer, names, panelId = "left") {
  const expected = JSON.stringify([...names].sort());
  await expectPanelSnapshot(observer, panelId, panel => {
    const selected = (panel.selectedEntries ?? []).map(entry => entry.name).sort();
    return JSON.stringify(selected) === expected && panel.selection.length === names.length;
  }, `${panelId} selection [${names.join(", ")}]`);
}

async function expectSize(observer, name, size, panelId = "left") {
  await expectPanelSnapshot(observer, panelId, panel =>
    panel.entries.find(entry => entry.name === name)?.size === size && !panel.calculatingSize.includes(name),
  `${panelId} calculated ${name} size ${size}`);
}

async function expectPanelSnapshot(observer, panelId, matches, label) {
  // The GUI receives its own intent replies. The observer needs a snapshot.
  await waitFor(async () => {
    await refreshPanelState(observer);
    return matches(observer.state.panels[panelId]);
  }, { label, interval: 400 });
}

async function expectListingFocus(browser, panelId = "left") {
  await waitFor(() => browser.execute(id => document.activeElement?.getAttribute("data-testid") === `panel-${id}`, panelId),
    { label: `${panelId} listing focus` });
}

async function selectionIntentCount(browser) {
  return browser.execute(() => window.__panelSelectionIntents.length);
}

async function verifyRepeatedSpace(browser) {
  const result = await browser.execute(() => {
    const before = window.__panelSelectionIntents.length;
    const consumed = [false, true].map(shiftKey => {
      const event = new KeyboardEvent("keydown", { key: " ", code: "Space", shiftKey, repeat: true, bubbles: true, cancelable: true });
      document.activeElement.dispatchEvent(event);
      return event.defaultPrevented;
    });
    return { consumed, sent: window.__panelSelectionIntents.length - before };
  });
  if (!result.consumed.every(Boolean) || result.sent !== 0) throw new Error(`Held Space/Shift+Space executed another action: ${JSON.stringify(result)}`);
}

async function shiftSpace(browser) {
  await browser.performActions([{
    type: "key", id: "keyboard", actions: [
      { type: "keyDown", value: "\uE008" },
      { type: "keyDown", value: " " },
      { type: "keyUp", value: " " },
      { type: "keyUp", value: "\uE008" },
    ],
  }]);
  await browser.releaseActions();
}
