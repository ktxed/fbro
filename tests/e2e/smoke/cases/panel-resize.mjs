import { FbroObserver } from "../observer.mjs";
import { pressWindowKey } from "../browser.mjs";
import { waitFor } from "../wait.mjs";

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

    // The backend snaps to 5% steps and clamps to the minimum.
    observer.sendIntent("SetPanelSplit", undefined, { percent: 57 });
    await waitSplit(55, "split snapped to 5%");
    observer.sendIntent("SetPanelSplit", undefined, { percent: 5 });
    await waitSplit(25, "split clamped to the minimum");
    observer.sendIntent("SetPanelSplit", undefined, { percent: 100 });
    await waitSplit(75, "split clamped on the right");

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
