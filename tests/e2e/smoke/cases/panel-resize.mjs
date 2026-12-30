import assert from "node:assert/strict";
import { FbroObserver } from "../observer.mjs";
import { pressWindowKey } from "../browser.mjs";
import { waitFor } from "../wait.mjs";

const sourceBar = panelId => `[data-testid="panel-${panelId}"] .panel__volumes`;
const bar = sourceBar("left");

// Compare positions within each layout. A zoom or a new split can move the
// entire header, but scrolling the sources must never move its controls.
export async function sourceBarGeometry(browser, panelId = "left") {
  return waitFor(() => browser.execute(selector => {
    const header = document.querySelector(selector);
    const strip = header.querySelector(".panel__volumes-list");
    const [prev, next] = header.querySelectorAll(".panel__volumes-arrow");
    const group = header.querySelector(".panel__view-controls");
    const { x, y, width, height } = group.getBoundingClientRect();
    if (x + width > header.getBoundingClientRect().right + 1 || strip.clientWidth <= 4) return false;
    const overflow = strip.scrollWidth - strip.clientWidth;
    if (prev.disabled !== (strip.scrollLeft <= 0) || next.disabled !== (strip.scrollLeft >= overflow - 1)) return false;
    for (const button of [prev, next, ...group.querySelectorAll("button")]) {
      const rect = button.getBoundingClientRect();
      if (!button.contains(document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2))) return false;
    }
    return { group: { x, y, width, height }, height: header.offsetHeight,
      viewport: strip.clientWidth, overflow, scroll: strip.scrollLeft };
  }, sourceBar(panelId)), { label: "reachable source controls and arrows matching the scroll range" });
}

async function scrollSources(browser) {
  const before = await sourceBarGeometry(browser);
  assert.ok(before.overflow > 1, "narrow panel must overflow");
  await browser.$(bar + " .panel__volumes-arrow:last-of-type").click();
  let previous = 0;
  const after = await waitFor(async () => {
    const current = await sourceBarGeometry(browser);
    if (current.scroll > 0 && current.scroll === previous) return current;
    previous = current.scroll;
  }, { label: "source arrow scroll settles" });
  assert.ok(after.scroll <= before.viewport, "source arrow skipped a viewport");
  assert.deepEqual(after.group, before.group);
  assert.equal(after.height, before.height);
  await browser.$(bar + " .panel__volumes-arrow:first-of-type").click();
  await waitFor(async () => (await sourceBarGeometry(browser)).scroll === 0, { label: "scroll back to first source" });
}

// Resizable panel width: backend-snapped split shared between clients,
// divider drag with its percentage overlay, palette reset, and the minimum.
export async function runPanelResizeFlow(browser, observer) {
  const previousMin = observer.state.settings.general.panelMinWidthPercent;
  const peer = new FbroObserver("panel-resize-peer", observer.url);
  const isMac = await browser.execute(() => navigator.platform.startsWith("Mac"));
  const split = () => observer.state.layout.splitPercent;
  const waitSplit = (value, label) => waitFor(async () =>
    observer.state.layout.splitPercent === value && peer.state.layout.splitPercent === value,
  { timeout: 10_000, label });
  const leftWidth = () => browser.execute(() =>
    document.querySelector('[data-testid="panel-left"]').getBoundingClientRect().width);
  const layoutWidth = () => browser.execute(() =>
    document.querySelector(".layout").getBoundingClientRect().width);

  try {
    await peer.connect();
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: 25 });
    observer.sendIntent("ResetPanelWidths", undefined, {});
    await waitSplit(50, "even split");
    const original = await sourceBarGeometry(browser);

    // The backend snaps to 5% steps and clamps to the minimum.
    observer.sendIntent("SetPanelSplit", undefined, { percent: 57 });
    await waitSplit(55, "split snapped to 5%");
    observer.sendIntent("SetPanelSplit", undefined, { percent: 5 });
    await waitSplit(25, "split clamped to the minimum");
    await scrollSources(browser);
    const modifier = isMac ? { meta: true } : { ctrl: true };
    await pressWindowKey(browser, "=", modifier);
    try {
      await waitFor(async () => (await sourceBarGeometry(browser)).height > original.height, { label: "zoomed source bar" });
      await scrollSources(browser);
    } finally {
      await pressWindowKey(browser, "-", modifier);
    }
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: 10 });
    observer.sendIntent("SetPanelSplit", undefined, { percent: 10 });
    await waitSplit(10, "smallest supported split");
    assert.equal((await sourceBarGeometry(browser)).height, original.height);
    // Some Wayland compositors ignore WebDriver window resize requests.
    // Exercise the space available at 10% of an 800px window directly.
    await browser.execute(selector => { document.querySelector(selector).style.width = "78px"; }, bar);
    try {
      assert.equal((await sourceBarGeometry(browser)).height, original.height);
      await scrollSources(browser);
    } finally {
      await browser.execute(selector => document.querySelector(selector).style.removeProperty("width"), bar);
    }
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: 25 });
    observer.sendIntent("SetPanelSplit", undefined, { percent: 100 });
    await waitSplit(75, "split clamped on the right");
    const wide = await sourceBarGeometry(browser);
    assert.equal(wide.height, original.height);
    assert.equal(wide.overflow, 0);

    // The rendered width follows the backend split.
    const ratio = (await leftWidth()) / (await layoutWidth());
    if (Math.abs(ratio - 0.75) > 0.03) throw new Error(`Left panel is ${ratio} of the layout, expected 0.75`);

    // Raising the minimum pulls the divider back inside bounds.
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: 35 });
    await waitSplit(65, "split re-clamped by a larger minimum");

    // Dragging the divider shows both percentages and snaps.
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: 25 });
    observer.sendIntent("ResetPanelWidths", undefined, {});
    await waitSplit(50, "even split before drag");
    const divider = await browser.$('[data-testid="panel-divider"]');
    await divider.waitForDisplayed();
    const layoutBox = await browser.execute(() => {
      const r = document.querySelector(".layout").getBoundingClientRect();
      return { left: r.left, width: r.width };
    });
    const target = Math.round(layoutBox.left + 2 + (layoutBox.width - 4) * 0.6);
    const dividerBox = await browser.execute(() => {
      const r = document.querySelector('[data-testid="panel-divider"]').getBoundingClientRect();
      return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) };
    });
    await browser.performActions([{
      type: "pointer", id: "mouse", parameters: { pointerType: "mouse" },
      actions: [
        { type: "pointerMove", duration: 0, origin: "viewport", x: dividerBox.x, y: dividerBox.y },
        { type: "pointerDown", button: 0 },
        { type: "pointerMove", duration: 100, origin: "viewport", x: Math.round((dividerBox.x + target) / 2), y: dividerBox.y },
        { type: "pointerMove", duration: 100, origin: "viewport", x: target, y: dividerBox.y },
      ],
    }]);
    await waitSplit(60, "divider drag").catch(async (error) => {
      const seen = await browser.execute(() => ({
        layoutClass: document.querySelector(".layout")?.className,
        split: document.querySelector(".layout")?.getAttribute("style"),
        viewport: { w: window.innerWidth, h: window.innerHeight },
      }));
      throw new Error(`${error.message} (backend split ${split()}, divider at ${JSON.stringify(dividerBox)}, `
        + `target x ${target}, page ${JSON.stringify(seen)})`);
    });
    const badges = await browser.execute(() => [...document.querySelectorAll(".layout__split-badge")].map((el) => el.textContent));
    if (badges.join(",") !== "60%,40%") throw new Error(`Drag overlay showed ${badges.join(",")}`);
    await browser.performActions([{
      type: "pointer", id: "mouse", parameters: { pointerType: "mouse" },
      actions: [{ type: "pointerUp", button: 0 }],
    }]);
    await waitFor(() => browser.execute(() => !document.querySelector(".layout__split-badge")),
      { label: "overlay hidden after drag" });

    // Keyboard: palette commands move and reset the divider.
    const runPaletteCommand = async (title) => {
      await browser.execute(() => document.querySelector('[data-testid="panel-left"]')?.focus());
      await pressWindowKey(browser, "p", { shift: true, ...(isMac ? { meta: true } : { ctrl: true }) });
      const search = await browser.$(".command-palette__input");
      await search.waitForDisplayed();
      await search.setValue(title);
      await browser.keys("Enter");
    };
    await runPaletteCommand("Move Panel Divider Left");
    await waitSplit(55, "palette moves the divider left");
    await runPaletteCommand("Reset Panel Widths");
    await waitSplit(50, "palette resets panel widths");
    if (split() !== 50) throw new Error("Reset did not restore an even split");
  } finally {
    observer.sendIntent("SetGeneralOption", undefined, { key: "panelMinWidthPercent", value: previousMin });
    observer.sendIntent("ResetPanelWidths", undefined, {});
    peer.close();
  }
}
